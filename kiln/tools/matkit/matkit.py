"""matkit.py: the image half of Kiln's material pipeline. The Rust half (`matkit`) reads the install.

    py -I matkit.py fetch   <spec.json>   download the spec's CC0 scans into the cache
    py -I matkit.py scans   <spec.json>   build the scanned materials into the override folder
    py -I matkit.py upscale <spec.json>   AI-upscale the area's other textures into the override folder
    py -I matkit.py check                 fail on anything that would draw wrong or break budget
    py -I matkit.py index                 rewrite index.json
    py -I matkit.py meta    <spec.json>   rewrite every material.json to the current field rules (no re-encode)
    py -I matkit.py prune   <spec.json>   remove live materials the spec no longer owns
    py -I matkit.py preview <spec.json> <dir>   live + staged materials, hard-linked, for shots

Override folder: KILN_MATERIALS, default %USERPROFILE%\\Kiln-data\\materials (not AppData: Windows redirects
a packaged app's AppData writes to a private store the game can't see). Contract: docs/MATERIALS.md.
Cache (downloads, extracted textures, intermediates): KILN_CACHE, default E:\\KilnCache.
Tools: texconv (BC7) and realesrgan-ncnn-vulkan, found in <cache>/tools or set with KILN_TEXCONV and KILN_ESRGAN.
Needs only Pillow and numpy. Never writes into the repo.

Budgets (after SNARK): every material has a size and MB budget, one heavy job runs at a time,
and a build is skipped when its inputs, settings and this script haven't changed.
"""
import hashlib, io, json, os, shutil, struct, subprocess, sys, tempfile, time, urllib.request
import numpy as np
from PIL import Image, ImageFile

Image.MAX_IMAGE_PIXELS = 16384 * 16384
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.environ.get("KILN_MATERIALS") or os.path.join(os.environ.get("USERPROFILE", "."), "Kiln-data", "materials")
CACHE = os.environ.get("KILN_CACHE") or r"E:\KilnCache"
# Scans not yet cleared for the live folder build here (same drive as ROOT, so previews can hard-link).
STAGE = os.environ.get("KILN_MATERIALS_STAGE") or os.path.join(os.path.dirname(ROOT), "staging")
UA = {"User-Agent": "kiln-matkit/0.1"}
# Bump a builder's version when its output changes; builds with the old version redo themselves.
SCAN_VERSION = "scan-3"
UPSCALE_VERSION = "upscale-3"


def log(*a):
    print(*a, flush=True)


# ---------- one heavy job at a time ----------

class Lock:
    def __init__(self):
        self.p = os.path.join(CACHE, ".matkit.lock")

    def __enter__(self):
        os.makedirs(CACHE, exist_ok=True)
        try:
            fd = os.open(self.p, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        except FileExistsError:
            sys.exit(f"matkit: another job holds {self.p} (delete it if no matkit is running)")
        os.write(fd, str(os.getpid()).encode()); os.close(fd)

    def __exit__(self, *e):
        os.remove(self.p)


# ---------- DDS writing ----------

DXGI = {"BC1_SRGB": 72, "BC3_SRGB": 78, "BC5_UNORM": 83, "BC7_UNORM": 98, "BC7_SRGB": 99, "RGBA8": 28, "RGBA8_SRGB": 29}
BLOCK = {"BC1_SRGB": 8, "BC3_SRGB": 16, "BC5_UNORM": 16, "BC7_UNORM": 16, "BC7_SRGB": 16}
PIL_BCN = {"BC1_SRGB": 1, "BC3_SRGB": 3, "BC5_UNORM": 5}


def _dds_header(w, h, mips, fmt):
    flags = 0x1 | 0x2 | 0x4 | 0x1000 | 0x20000 | 0x80000
    linear = (max(1, (w + 3) // 4) * max(1, (h + 3) // 4) * BLOCK[fmt]) if fmt in BLOCK else w * h * 4
    hdr = struct.pack("<4s7I", b"DDS ", 124, flags, h, w, linear, 0, mips) + b"\0" * 44
    hdr += struct.pack("<2I4s5I", 32, 0x4, b"DX10", 0, 0, 0, 0, 0)
    hdr += struct.pack("<5I", 0x1000 | 0x400000 | 0x8, 0, 0, 0, 0)
    return hdr + struct.pack("<5I", DXGI[fmt], 3, 0, 1, 0)


def _encode_level(im, fmt):
    if fmt.startswith("RGBA8"):
        return im.convert("RGBA").tobytes()
    buf = io.BytesIO()
    src = im.convert("RGB" if fmt == "BC5_UNORM" else "RGBA")
    ImageFile._save(src, buf, [ImageFile._Tile("bcn", (0, 0) + src.size, 0, (PIL_BCN[fmt],))])
    return buf.getvalue()


def tool(env, *rel):
    p = os.environ.get(env) or os.path.join(CACHE, "tools", *rel)
    return p if os.path.exists(p) else None


def write_dds(path, levels, fmt):
    """levels: PIL images, largest first, each half the last. Returns the format written."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if fmt.startswith("BC7"):
        tc = tool("KILN_TEXCONV", "texconv", "texconv.exe")
        if tc:
            return _texconv_bc7(tc, path, levels, fmt)
        fmt = "BC3_SRGB" if fmt == "BC7_SRGB" else "RGBA8"
    w, h = levels[0].size
    with open(path + ".tmp", "wb") as f:
        f.write(_dds_header(w, h, len(levels), fmt))
        for lv in levels:
            f.write(_encode_level(lv, fmt))
    os.replace(path + ".tmp", path)
    return fmt


def _texconv_bc7(tc, path, levels, fmt):
    """Our own mip chain (filtered in linear light) goes in uncompressed; texconv only compresses it."""
    os.makedirs(os.path.join(CACHE, "tmp"), exist_ok=True)
    with tempfile.TemporaryDirectory(dir=os.path.join(CACHE, "tmp")) as td:
        raw = os.path.join(td, "in.dds")
        write_dds(raw, levels, "RGBA8_SRGB" if fmt == "BC7_SRGB" else "RGBA8")
        # Both ends carry their colour space in the DXGI format, so texconv converts nothing.
        args = [tc, "-nologo", "-y", "-f", {"BC7_SRGB": "BC7_UNORM_SRGB"}.get(fmt, fmt), "-m", str(len(levels)), "-o", td, "-sx", "_out", raw]
        subprocess.run(args, check=True, stdout=subprocess.DEVNULL)
        shutil.move(os.path.join(td, "in_out.dds"), path)
    return fmt


# ---------- pixels ----------

def srgb_to_lin(a):
    return np.where(a <= 0.04045, a / 12.92, ((a + 0.055) / 1.055) ** 2.4)


def lin_to_srgb(a):
    a = np.clip(a, 0, 1)
    return np.where(a <= 0.0031308, a * 12.92, 1.055 * a ** (1 / 2.4) - 0.055)


def _half(a):
    h, w = a.shape[:2]
    if h > 1 and w > 1:
        return (a[0::2, 0::2] + a[1::2, 0::2] + a[0::2, 1::2] + a[1::2, 1::2]) * 0.25
    return (a[0::2] + a[1::2]) * 0.5 if h > 1 else (a[:, 0::2] + a[:, 1::2]) * 0.5


def mips(a, kind):
    """a: float32 HxWxC in 0..1. kind: 'srgb' (filter in linear light), 'normal' (renormalise), 'linear'."""
    out = []
    has_a = a.shape[2] == 4
    cur = srgb_to_lin(a[..., :3]) if kind == "srgb" else a[..., :3]
    alpha = a[..., 3:] if has_a else None
    while True:
        if kind == "srgb":
            rgb = lin_to_srgb(cur)
        elif kind == "normal":
            v = cur * 2 - 1
            v[..., 2] = np.maximum(v[..., 2], 0)
            v /= np.maximum(np.linalg.norm(v, axis=2, keepdims=True), 1e-6)
            rgb = v * 0.5 + 0.5
        else:
            rgb = cur
        px = rgb if alpha is None else np.concatenate([rgb, alpha], axis=2)
        out.append(Image.fromarray((np.clip(px, 0, 1) * 255 + 0.5).astype(np.uint8)))
        if cur.shape[0] == 1 and cur.shape[1] == 1:
            return out
        cur = _half(cur)
        if alpha is not None:
            alpha = _half(alpha)


def load(path, size=None, mode="RGB"):
    im = Image.open(path).convert(mode)
    if size and im.size != (size, size):
        im = im.resize((size, size), Image.LANCZOS)
    return np.asarray(im, dtype=np.float32) / 255.0


def match_tint(scan, ref, keep_hue=0.5):
    """Recolours a scan toward the Skyrim texture it replaces, in linear light.
    Brightness: the scan's own detail around Skyrim's mean, with contrast moved toward Skyrim's but
    capped (big gains blew mortar out to white). Colour: Skyrim's mean hue, keeping `keep_hue` of the
    scan's own colour variation around it. Shifting each channel separately made blue blotches when
    the scan's hue was far from Skyrim's (orange soil onto grey cliff)."""
    s, r = srgb_to_lin(scan[..., :3]), srgb_to_lin(ref[..., :3])
    w = np.array([0.2126, 0.7152, 0.0722], np.float32)
    ls, lr = s @ w, r @ w
    gain = float(np.clip(np.sqrt((lr.std() + 1e-6) / (ls.std() + 1e-6)), 0.75, 1.35))
    lum = np.maximum(lr.mean() + (ls - ls.mean()) * gain, 0)
    cs = s / np.maximum(ls, 1e-4)[..., None]                       # per-pixel colour, unit luminance
    cs_mean = s.reshape(-1, 3).mean(0) / max(ls.mean(), 1e-6)
    cr_mean = r.reshape(-1, 3).mean(0) / max(lr.mean(), 1e-6)
    col = cr_mean * (np.maximum(cs, 1e-4) / cs_mean) ** keep_hue
    col /= np.maximum(col @ w, 1e-4)[..., None]
    out = lum[..., None] * col
    return lin_to_srgb(out), {"lum_gain": round(gain, 4), "hue": cr_mean.round(4).tolist(), "keep_hue": keep_hue}


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


# ---------- the install (through the Rust half) ----------

def matkit_exe():
    for p in [os.environ.get("KILN_MATKIT", ""), os.path.join(os.environ.get("TEMP", ""), "kiln-target-tex", "release", "matkit.exe"),
              os.path.join(os.environ.get("TEMP", ""), "kiln-target", "release", "matkit.exe")]:
        if p and os.path.exists(p):
            return p
    sys.exit("matkit: build the Rust half first: cargo build --release in kiln/tools/matkit (or set KILN_MATKIT)")


def data_dir():
    d = os.environ.get("SKYRIM_DATA")
    if d:
        return d
    for drv in "CDEFGHIJ":
        for rel in [r"SteamLibrary\steamapps\common\Skyrim Special Edition\Data", r"Program Files (x86)\Steam\steamapps\common\Skyrim Special Edition\Data"]:
            p = f"{drv}:\\{rel}"
            if os.path.exists(os.path.join(p, "Skyrim.esm")):
                return p
    sys.exit("matkit: set SKYRIM_DATA to the install's Data folder")


def skyrim_tex(key, suffix=""):
    """Path of an extracted copy of the user's texture (cached on E:, never in the repo)."""
    rel = f"textures/{key}{suffix}.dds"
    p = os.path.join(CACHE, "skyrim", rel)
    if not os.path.exists(p):
        subprocess.run([matkit_exe(), "extract", data_dir(), os.path.join(CACHE, "skyrim"), rel], check=True, stdout=subprocess.DEVNULL)
    return p if os.path.exists(p) else None


def survey(spec):
    a = spec["area"]
    p = os.path.join(CACHE, f"survey_{a['cell'][0]}_{a['cell'][1]}_{a['radius']}.json")
    if not os.path.exists(p):
        out = subprocess.run([matkit_exe(), "survey", data_dir(), str(a["cell"][0]), str(a["cell"][1]), str(a["radius"])], check=True, capture_output=True)
        open(p, "wb").write(out.stdout)
    return {e["path"][len("textures/"):-4]: e for e in json.load(open(p))}


# ---------- fetching CC0 scans ----------

PH_MAPS = {"Diffuse": "albedo", "nor_dx": "normal_dx", "Rough": "roughness", "AO": "ao", "Displacement": "height"}


def get_json(url):
    return json.load(urllib.request.urlopen(urllib.request.Request(url, headers=UA)))


def fetch_polyhaven(pid, res="4k"):
    d = os.path.join(CACHE, "raw", "polyhaven", pid)
    meta_p = os.path.join(d, "source.json")
    if os.path.exists(meta_p):
        return json.load(open(meta_p))
    os.makedirs(d, exist_ok=True)
    info, files = get_json(f"https://api.polyhaven.com/info/{pid}"), get_json(f"https://api.polyhaven.com/files/{pid}")
    meta = {"source": "Poly Haven", "id": pid, "name": info["name"], "url": f"https://polyhaven.com/a/{pid}",
            "authors": list(info.get("authors", {}).keys()), "licence": "CC0-1.0", "resolution": res,
            "real_width_m": round(info["dimensions"][0] / 1000, 3) if info.get("dimensions") else None,
            "downloaded": time.strftime("%Y-%m-%d"), "maps": {}}
    for k, role in PH_MAPS.items():
        if k not in files:
            continue
        f = files[k][res]["jpg"]
        dst = os.path.join(d, os.path.basename(f["url"]))
        log(f"  {pid}: {role} {f['size'] // 1048576} MB")
        data = urllib.request.urlopen(urllib.request.Request(f["url"], headers=UA)).read()
        if hashlib.md5(data).hexdigest() != f["md5"]:
            sys.exit(f"matkit: {f['url']} failed its checksum")
        open(dst + ".tmp", "wb").write(data); os.replace(dst + ".tmp", dst)
        meta["maps"][role] = {"file": os.path.basename(dst), "url": f["url"], "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}
    json.dump(meta, open(meta_p, "w"), indent=1)
    return meta


def cmd_fetch(spec):
    ids = sorted({v["src"] for v in spec["scans"].values()})
    for s in ids:
        src, pid = s.split(":")
        assert src == "polyhaven", s
        m = fetch_polyhaven(pid)
        log(f"{s}: {len(m['maps'])} maps, {m['real_width_m']} m wide")


# ---------- building materials ----------

def write_material(d, meta):
    with open(os.path.join(d, "material.json.tmp"), "w") as f:
        json.dump(meta, f, indent=1)
    os.replace(os.path.join(d, "material.json.tmp"), os.path.join(d, "material.json"))


TERRAIN_TILE_M = 512 * 0.0142875  # the renderer's terrain tile: 512 game units


def settle_meta(m, used):
    """Fields agreed with the renderer (docs/MATERIALS.md). Metadata only: rewriting it never re-encodes.
    uv_scale (meshes) = Skyrim's measured metres per UV / the scan's tile metres; terrain_uv_scale is
    relative to the renderer's 7.3 m terrain tile. Upscales keep Skyrim's tiling: 1 for both.
    No "tint": colour matching is baked into albedo (recorded as colour_match), so nothing multiplies it."""
    m.pop("tint", None)
    m["normal_y"] = "-y"  # every normal map here is in Skyrim's DirectX convention
    w = m.get("real_width_m")
    if w and m["source"].startswith("polyhaven:"):
        mpuv = (used or {}).get("m_per_uv")
        m["uv_scale"] = [round(mpuv / w, 3)] * 2 if mpuv else [1, 1]
        m["terrain_uv_scale"] = [round(TERRAIN_TILE_M / w, 3)] * 2
        # A scan of a land texture must not land on the meshes that share the path (cut-out decals).
        m["terrain_only"] = (used or {}).get("kind") == "terrain"
    else:
        m["uv_scale"], m["terrain_uv_scale"] = [1, 1], [1, 1]
    return m


def cmd_meta(spec):
    """Rewrites every material.json to the current field rules, without touching the DDS files."""
    sv = survey(spec)
    for root in (ROOT, STAGE):
        for key, dp, m in list(materials(root)):
            if isinstance(m.get("tint"), dict):
                m["colour_match"] = m["tint"]
            write_material(dp, settle_meta(m, sv.get(key)))
        cmd_index(root)


def up_to_date(d, h):
    p = os.path.join(d, "material.json")
    return os.path.exists(p) and json.load(open(p)).get("inputs") == h


def cmd_scans(spec):
    b = spec["budget"]
    sv = survey(spec)
    out = ROOT if spec.get("scans_live") else STAGE
    for key, s in spec["scans"].items():
        pid = s["src"].split(":")[1]
        src = fetch_polyhaven(pid)
        d = os.path.join(out, key)
        h = hashlib.sha256(json.dumps([key, s, b, SCAN_VERSION, sorted(m["sha256"] for m in src["maps"].values())]).encode()).hexdigest()[:24]
        if up_to_date(d, h):
            log(f"{key}: up to date"); continue
        t0 = time.time()
        raw = lambda role: os.path.join(CACHE, "raw", "polyhaven", pid, src["maps"][role]["file"])
        ref = skyrim_tex(key)
        alb = load(raw("albedo"), b["albedo"])
        tint = None
        # Detail sets add only the scan's variation over Skyrim's own colour (the renderer divides by
        # the scan's mean), so their albedo stays as photographed: no colour match.
        if ref and s["mode"] == "replace":
            alb, tint = match_tint(alb, load(ref, 1024))
        fm = {"albedo": write_dds(os.path.join(d, "albedo.dds"), mips(alb, "srgb"), "BC7_SRGB")}
        del alb
        fm["normal"] = write_dds(os.path.join(d, "normal.dds"), mips(load(raw("normal_dx"), b["normal"]), "normal"), "BC5_UNORM")
        n = b["orm"]
        chan = lambda role, dflt: load(raw(role), n, "L") if role in src["maps"] else np.full((n, n), dflt, np.float32)
        orm = np.stack([chan("ao", 1.0), chan("roughness", 0.8), np.zeros((n, n), np.float32), chan("height", 0.5)], axis=2)
        fm["orm"] = write_dds(os.path.join(d, "orm.dds"), mips(orm, "linear"), "BC7_UNORM")
        used = sv.get(key, {})
        m_uv = used.get("m_per_uv")
        meta = {"version": 1, "mode": s["mode"], "source": s["src"], "res": b["albedo"], "orm_res": n,
                **{k: s[k] for k in ("detail_far_m", "detail_albedo", "detail_normal") if k in s},
                # A spec may set the detail scale itself (finer grain than the scan's own tile).
                "real_width_m": s.get("real_width_m", src["real_width_m"]), "skyrim_m_per_uv": m_uv,
                "colour_match": tint, "channels": {"ao": "ao" in src["maps"], "roughness": "roughness" in src["maps"], "metal": False, "height": "height" in src["maps"]},
                "formats": fm, "licence": src["licence"], "credit": f"\"{src['name']}\" by {', '.join(src['authors'])} ({src['url']}), CC0 1.0, {src['resolution'].upper()} maps, colour matched by Kiln",
                "inputs": h}
        write_material(d, settle_meta(meta, used))
        log(f"{key}: {s['src']} {s['mode']} uv_scale={meta['uv_scale'][0]} terrain={meta['terrain_uv_scale'][0]} in {time.time() - t0:.0f}s")
    cmd_index(out)


ESRGAN_MODEL = os.environ.get("KILN_ESRGAN_MODEL", "realesrgan-x4plus")  # the spec's "upscale_model" wins


def esrgan(src_png, dst_png):
    exe = tool("KILN_ESRGAN", "realesrgan", "realesrgan-ncnn-vulkan.exe")
    if not exe:
        sys.exit("matkit: Real-ESRGAN not found in <cache>/tools/realesrgan (or set KILN_ESRGAN)")
    # GPU 0 is the discrete card on this machine; ncnn also lists the iGPU. Tiles keep VRAM small.
    subprocess.run([exe, "-i", src_png, "-o", dst_png, "-n", ESRGAN_MODEL, "-s", "4", "-t", "256", "-g", os.environ.get("KILN_ESRGAN_GPU", "0")],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def upscale_rgb(rgb, out_size, work):
    """rgb: uint8 HxWx3. Wraps the texture with a margin first so its edges stay tileable."""
    h, w = rgb.shape[:2]
    m = max(8, h // 16)
    padded = np.pad(rgb, ((m, m), (m, m), (0, 0)), mode="wrap")
    a, b = os.path.join(work, "a.png"), os.path.join(work, "b.png")
    Image.fromarray(padded).save(a)
    esrgan(a, b)
    big = Image.open(b).convert("RGB")
    s = big.width // padded.shape[1]
    big = big.crop((m * s, m * s, (m + w) * s, (m + h) * s))
    if big.size != out_size:
        big = big.resize(out_size, Image.LANCZOS)
    return back_project(big, rgb)


def back_project(big, src, rounds=2):
    """Makes the upscale shrink back to its source exactly: the model may add fine detail, never shift
    colour or brightness (the check measures this). Each round adds back what shrinking loses."""
    a = np.asarray(big, np.float32)
    s = src.astype(np.float32)
    for _ in range(rounds):
        down = np.asarray(Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)).resize((s.shape[1], s.shape[0]), Image.BOX), np.float32)
        err = s - down
        up = np.stack([np.asarray(Image.fromarray(err[..., c], "F").resize(big.size, Image.BICUBIC)) for c in range(3)], axis=2)
        a = a + up
    return Image.fromarray(np.clip(a + 0.5, 0, 255).astype(np.uint8))


def upscale_factor(e, b):
    """1, 2 or 4: the smallest step that reaches the target texel density on the surfaces using this
    texture (survey's metres per UV; terrain-only textures use the renderer's 7.3 m tile), capped at
    the albedo budget. 1 means Skyrim's own texture is already dense enough: no override."""
    side = (e["w"] * e["h"]) ** 0.5
    need = b["upscale_px_per_m"] * (e.get("m_per_uv") or TERRAIN_TILE_M) / side
    f = 1
    while f < need and f < 4 and max(e["w"], e["h"]) * f * 2 <= b["albedo"]:
        f *= 2
    return f


def cmd_upscale(spec):
    global ESRGAN_MODEL
    ESRGAN_MODEL = spec.get("upscale_model", ESRGAN_MODEL)
    b = spec["budget"]
    sv = survey(spec)
    skip = spec["upscale_skip"]
    keys = [k for k, e in sv.items() if k not in spec["scans"] and e["w"] > 0 and not any(t in k for t in skip)]
    os.makedirs(os.path.join(CACHE, "tmp"), exist_ok=True)
    for key in sorted(keys, key=lambda k: -sv[k]["area_m2"]):
        e = sv[key]
        d = os.path.join(ROOT, key)
        f = upscale_factor(e, b)
        if f == 1:
            if os.path.exists(d):
                shutil.rmtree(d)
            why = "already at the size budget" if max(e["w"], e["h"]) * 2 > b["albedo"] else f"dense enough at {e.get('m_per_uv')} m per UV"
            log(f"{key}: {e['w']}x{e['h']} {why}, Skyrim's own"); continue
        src = skyrim_tex(key)
        nkey = (e.get("normal") or "")[len("textures/"):-4] or None
        nsrc = skyrim_tex(nkey) if nkey else None
        im = Image.open(src).convert("RGBA")
        size = (im.width * f, im.height * f)
        # Land-only textures (no mesh uses them) ship a BC5 normal: terrain never reads Skyrim's specular
        # mask, and BC5 shares the scans' terrain array. Anything a mesh uses keeps BC7 with the mask.
        land_only = e["kind"] == "terrain" and not e.get("m_per_uv")
        h = hashlib.sha256(json.dumps([key, size, UPSCALE_VERSION, ESRGAN_MODEL, sha256(src), sha256(nsrc) if nsrc else None] + (["bc5"] if land_only else [])).encode()).hexdigest()[:24]
        if up_to_date(d, h):
            log(f"{key}: up to date"); continue
        # Built before sizes went into the key: same size and same old key means nothing to redo.
        h_old = hashlib.sha256(json.dumps([key, b, UPSCALE_VERSION, sha256(src), sha256(nsrc) if nsrc else None]).encode()).hexdigest()[:24]
        if up_to_date(d, h_old) and json.load(open(os.path.join(d, "material.json")))["res"] == max(size):
            m = json.load(open(os.path.join(d, "material.json"))); m["inputs"] = h; write_material(d, m)
            log(f"{key}: up to date (rekeyed)"); continue
        t0 = time.time()
        if os.path.exists(d):
            shutil.rmtree(d)  # a rebuild may drop roles (old orm.dds must not linger for the loader)
        with tempfile.TemporaryDirectory(dir=os.path.join(CACHE, "tmp")) as work:
            rgba = np.asarray(im)
            col = upscale_rgb(rgba[..., :3], size, work)
            # Alpha (cut-outs) is resized, not hallucinated: its edges must stay where Skyrim put them.
            alpha = im.getchannel("A").resize(size, Image.LANCZOS)
            alb = np.concatenate([np.asarray(col, np.float32), np.asarray(alpha, np.float32)[..., None]], axis=2) / 255
            has_alpha = e["alpha_test"] or e["alpha_blend"]
            fm = {"albedo": write_dds(os.path.join(d, "albedo.dds"), mips(alb if has_alpha else alb[..., :3], "srgb"), "BC7_SRGB")}
            ch = {"ao": False, "roughness": False, "metal": False, "height": False}
            if nsrc:
                nim = Image.open(nsrc).convert("RGBA")
                nsize = (nim.width * f, nim.height * f) if max(nim.size) * f <= b["normal"] else size
                narr = np.asarray(nim)
                # Skyrim's own form: RGB normal (upscaled, renormalised per mip) with its specular mask
                # in alpha (resized, not hallucinated), BC7. The renderer then shades it exactly as
                # vanilla, NIF gloss and all, only sharper. No ORM: nothing here knows real roughness.
                nrm = np.asarray(upscale_rgb(narr[..., :3], nsize, work), np.float32) / 255
                mask = np.asarray(nim.getchannel("A").resize(nsize, Image.LANCZOS), np.float32)[..., None] / 255
                if land_only:
                    fm["normal"] = write_dds(os.path.join(d, "normal.dds"), mips(nrm, "normal"), "BC5_UNORM")
                else:
                    fm["normal"] = write_dds(os.path.join(d, "normal.dds"), mips(np.concatenate([nrm, mask], axis=2), "normal"), "BC7_UNORM")
        meta = {"version": 1, "mode": "replace", "source": f"upscale:{ESRGAN_MODEL}", "res": max(size), "real_width_m": None,
                "skyrim_m_per_uv": e.get("m_per_uv"), "channels": ch, "formats": fm,
                "upscaled_from": [e["w"], e["h"]], "licence": "derived from the user's own Skyrim install; local only, never redistribute",
                "inputs": h}
        write_material(d, settle_meta(meta, e))
        log(f"{key}: {e['w']}x{e['h']} -> {size[0]}x{size[1]} in {time.time() - t0:.0f}s")
    # Upscales of keys the spec no longer upscales (skipped kinds, or now scanned) leave the live folder.
    for key, dp, m in list(materials(ROOT)):
        if m["source"].startswith("upscale:") and key not in keys:
            shutil.rmtree(dp); log(f"pruned {key}")
    cmd_index()


# ---------- index, credits, check ----------

def cmd_index(root=None):
    root = root or ROOT
    mats, credits = {}, []
    for dp, _, fs in os.walk(root):
        if "material.json" not in fs:
            continue
        key = os.path.relpath(dp, root).replace("\\", "/")
        m = json.load(open(os.path.join(dp, "material.json")))
        files = sorted(f for f in fs if f.endswith(".dds"))
        mats[key] = {"files": files, "res": m["res"], "mode": m["mode"], "source": m["source"],
                     "bytes": sum(os.path.getsize(os.path.join(dp, f)) for f in files)}
        if m["source"].startswith("polyhaven:"):
            credits.append((key, m["credit"]))
    os.makedirs(root, exist_ok=True)
    with open(os.path.join(root, "index.json"), "w") as f:
        json.dump({"version": 1, "materials": mats}, f, indent=1, sort_keys=True)
    with open(os.path.join(root, "CREDITS.md"), "w", encoding="utf-8") as f:
        f.write("# Credits\n\nScanned materials used by Kiln's local material overrides. All are CC0 1.0 "
                "(public domain); credit is given anyway. Upscaled textures are derived from your own Skyrim "
                "install and stay on this PC.\n\n")
        for src in sorted({c for _, c in credits}):
            f.write(f"- {src}. Used for: {', '.join(k for k, c in credits if c == src)}\n")
    total = sum(m["bytes"] for m in mats.values())
    log(f"index {root}: {len(mats)} materials, {total / 1e9:.2f} GB")
    return mats


def materials(root):
    for dp, _, fs in os.walk(root):
        if "material.json" in fs:
            yield os.path.relpath(dp, root).replace("\\", "/"), dp, json.load(open(os.path.join(dp, "material.json")))


def cmd_prune(spec):
    """Removes live materials the spec no longer owns: scans that aren't cleared for the live folder
    (or whose key left the spec), and upscales of keys a live scan now owns. Outputs only, never sources."""
    live_scans = set(spec["scans"]) if spec.get("scans_live") else set()
    gone = []
    for key, dp, m in list(materials(ROOT)):
        is_scan = m["source"].startswith("polyhaven:")
        if (is_scan and key not in live_scans) or (not is_scan and key in live_scans):
            shutil.rmtree(dp); gone.append(key)
    for k in gone:
        log(f"pruned {k}")
    cmd_index()


def cmd_preview(spec, out):
    """A throwaway root for shots: live materials plus staged scans, hard-linked (no copies). Until the
    renderer reads terrain_uv_scale, terrain keys get it written as uv_scale here."""
    if os.path.exists(out):
        shutil.rmtree(out)
    sv = survey(spec)
    for root in (ROOT, STAGE):
        for key, dp, m in materials(root):
            d = os.path.join(out, key)
            if os.path.exists(d):
                shutil.rmtree(d)  # a staged set stands in for the live one with the same key
            os.makedirs(d, exist_ok=True)
            for f in os.listdir(dp):
                if f.endswith(".dds"):
                    os.link(os.path.join(dp, f), os.path.join(d, f))
            if sv.get(key, {}).get("kind") == "terrain":
                m["uv_scale"] = m.get("terrain_uv_scale", m["uv_scale"])
            write_material(d, m)
    cmd_index(out)


def read_dds(path):
    b = open(path, "rb").read(148)
    h, w, mips = struct.unpack_from("<3I", b, 12)[0], struct.unpack_from("<I", b, 16)[0], struct.unpack_from("<I", b, 28)[0]
    fmt = struct.unpack_from("<I", b, 128)[0] if b[84:88] == b"DX10" else None
    return w, h, mips, fmt


def seam_ratio(a):
    """How much harder the wrap edges change than the interior: tiling seams show as a high ratio."""
    l = a @ np.array([0.2126, 0.7152, 0.0722], np.float32)
    inner = (np.abs(np.diff(l, axis=1)).mean() + np.abs(np.diff(l, axis=0)).mean()) / 2 + 1e-3
    edge = (np.abs(l[:, 0] - l[:, -1]).mean() + np.abs(l[0, :] - l[-1, :]).mean()) / 2
    return edge / inner


def cmd_check(spec=None):
    """Fails only on what would draw wrong or break a budget, never on taste (after SNARK's check)."""
    budget = (spec or {}).get("budget", {"mb_per_material": 52})
    faults, notes = [], []
    idx = json.load(open(os.path.join(ROOT, "index.json")))["materials"]
    for key, e in idx.items():
        d = os.path.join(ROOT, key)
        m = json.load(open(os.path.join(d, "material.json")))
        if "albedo.dds" not in e["files"]:
            faults.append(f"{key}: no albedo")
        for f in e["files"]:
            role = f[:-4]
            w, h, n, fmt = read_dds(os.path.join(d, f))
            full = int(np.log2(max(w, h))) + 1
            if n != full:
                faults.append(f"{key}/{f}: {n} mips, needs {full}")
            if w & (w - 1) or h & (h - 1):
                faults.append(f"{key}/{f}: {w}x{h} is not a power of two")
            if role == "normal" and m["source"].startswith("polyhaven:") and fmt != DXGI["BC5_UNORM"]:
                faults.append(f"{key}/{f}: a scan's normal must be BC5")
            if role == "normal" and m["source"].startswith("upscale:") and fmt != DXGI["BC7_UNORM"] and not (fmt == DXGI["BC5_UNORM"] and m.get("skyrim_m_per_uv") is None):
                faults.append(f"{key}/{f}: an upscale's normal must be BC7 with Skyrim's specular mask (BC5 only for land-only textures)")
        if e["bytes"] > budget["mb_per_material"] * 1048576:
            faults.append(f"{key}: {e['bytes'] / 1048576:.0f} MB, over the {budget['mb_per_material']} MB budget")
        if m["source"].startswith("polyhaven:") and m["uv_scale"] == [1, 1] and m["mode"] == "replace":
            notes.append(f"{key}: scan with uv_scale 1 (no measured Skyrim scale)")
        if "tint" in m or m.get("normal_y") != "-y":
            faults.append(f"{key}: material.json breaks the agreed fields (tint present or normal_y not -y)")
        if m["source"].startswith("upscale:"):
            # An upscale must shrink back to its source: anything else means the model invented content.
            src = skyrim_tex(key)
            if src:
                a = np.asarray(Image.open(src).convert("RGB"), np.float32)
                big = Image.open(os.path.join(d, "albedo.dds")).convert("RGB").resize((a.shape[1], a.shape[0]), Image.BOX)
                mse = np.mean((np.asarray(big, np.float32) - a) ** 2)
                db = 10 * np.log10(255 ** 2 / max(mse, 1e-9))
                if db < 30:
                    faults.append(f"{key}: upscale shrunk back is {db:.1f} dB from its source (under 30)")
                # Seams: a tiling texture must wrap as cleanly as Skyrim's own (SNARK: 4x the interior).
                big_full = np.asarray(Image.open(os.path.join(d, "albedo.dds")).convert("RGB"), np.float32)
                # The reference is Skyrim's own texture scaled to the same size, so smoothing alone can't trip it.
                ref = np.asarray(Image.open(src).convert("RGB").resize((big_full.shape[1], big_full.shape[0]), Image.BICUBIC), np.float32)
                r_up, r_src = seam_ratio(big_full), seam_ratio(ref)
                if r_up > max(4.0, 2.0 * r_src):
                    faults.append(f"{key}: wrap seam {r_up:.1f}x the interior (Skyrim's own at this size: {r_src:.1f}x)")
    total = sum(e["bytes"] for e in idx.values())
    for n in notes:
        log("note", n)
    for f in faults:
        log("FAULT", f)
    log(f"check: {len(idx)} materials, {total / 1e9:.2f} GB on disk, {len(faults)} faults")
    return 1 if faults else 0


if __name__ == "__main__":
    a = sys.argv[1:]
    if not a or a[0] not in ("fetch", "scans", "upscale", "check", "index", "meta", "prune", "preview"):
        print(__doc__); sys.exit(2)
    spec = json.load(open(a[1])) if len(a) > 1 else None
    if a[0] == "check":
        sys.exit(cmd_check(spec))
    if a[0] == "index":
        cmd_index(); sys.exit(0)
    if a[0] == "preview":
        cmd_preview(spec, a[2]); sys.exit(0)
    with Lock():
        {"fetch": cmd_fetch, "scans": cmd_scans, "upscale": cmd_upscale, "meta": cmd_meta, "prune": cmd_prune}[a[0]](spec)
