//! Copies one archive file out for inspection: extract <Data> <archive path> <out file>. Never into the repo.
use kiln_formats::bsa::Archives;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arch = Archives::open_data_dir(std::path::Path::new(&a[1])).unwrap();
    let data = arch.read(&a[2]).unwrap().expect("not in any archive");
    std::fs::write(&a[3], &data).unwrap();
    println!("{} bytes", data.len());
}
