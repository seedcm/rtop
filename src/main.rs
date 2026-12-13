//! rtop binary entry point.

fn main() {
    if let Err(error) = rtop::cli::run() {
        eprintln!("rtop: {error}");
        std::process::exit(1);
    }
}
