use std::io::{self, Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let offered = match std::env::args().nth(1).as_deref() {
        None => None,
        Some("--portal") => {
            const LIMIT: u64 = 256 * 1024;
            let mut input = String::new();
            io::stdin()
                .lock()
                .take(LIMIT + 1)
                .read_to_string(&mut input)?;
            if input.len() as u64 > LIMIT {
                return Err("The portal source list is too large".into());
            }
            Some(mosaic_shell_tools::share_sources::parse_sources(&input))
        }
        Some("--help" | "-h") => {
            println!("mosaic-share-picker [--portal]");
            return Ok(());
        }
        Some(_) => return Err("Usage: mosaic-share-picker [--portal]".into()),
    };

    if let Some(response) = mosaic_shell_tools::share_picker::pick(offered)? {
        println!("{response}");
    }
    Ok(())
}
