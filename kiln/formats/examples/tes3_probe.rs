use std::{error::Error, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let data = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: tes3_probe <Morrowind Data Files>")?,
    );
    println!("Data Files: {}", data.display());
    kiln_formats::tes3::exterior(&data)?.report()?;
    Ok(())
}
