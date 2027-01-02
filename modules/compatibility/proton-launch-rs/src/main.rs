fn main() {
    let status = mosaic_proton_launch::raw_cli(std::env::args_os().skip(1)).unwrap_or_else(|e| {
        eprintln!("mosaic-umu-run: {e}");
        1
    });
    std::process::exit(status)
}
