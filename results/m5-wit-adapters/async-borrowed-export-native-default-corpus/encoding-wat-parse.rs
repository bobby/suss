fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let bytes = wat::parse_file(&args[1]).expect("parse WAT");
    std::fs::write(&args[2], bytes).expect("write Wasm");
}
