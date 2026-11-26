//! Read the classic-format exterior outside the Imperial Prison from Oblivion Remastered.

use std::error::Error;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let data = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("OBLIVION_DATA"))
        .map(PathBuf::from)
        .ok_or("pass the Remastered ObvData/Data directory or set OBLIVION_DATA")?;
    println!("Reading {}", data.display());
    kiln_formats::tes4::exterior(&data)?.report()?;
    Ok(())
}
