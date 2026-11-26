//! Lists archive paths containing all the given words: find <Data> word word...
use kiln_formats::bsa::Archives;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arch = Archives::open_data_dir(std::path::Path::new(&a[1])).unwrap();
    let words: Vec<String> = a[2..].iter().map(|w| w.to_ascii_lowercase()).collect();
    let mut hits: Vec<&String> = arch.list.iter().flat_map(|b| b.names()).filter(|n| words.iter().all(|w| n.contains(w.as_str()))).collect();
    hits.sort(); hits.dedup();
    for h in hits.iter().take(60) { println!("{h}"); }
    println!("({} matches)", hits.len());
}
