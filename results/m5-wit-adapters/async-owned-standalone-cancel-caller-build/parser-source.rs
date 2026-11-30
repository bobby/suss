fn main() { let a=std::env::args().collect::<Vec<_>>(); let b=wat::parse_file(&a[1]).unwrap(); std::fs::write(&a[2],b).unwrap(); }
