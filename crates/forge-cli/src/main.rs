fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let here = std::env::current_dir().unwrap_or_else(|_| ".".into());
    match forge_cli::run(&arguments, &here) {
        Ok(message) => println!("{message}"),
        Err(error) => {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
    }
}
