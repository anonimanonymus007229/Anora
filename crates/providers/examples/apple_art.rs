fn main() {
    for name in std::env::args().skip(1) {
        println!("{name}: {:?}", providers::apple::artist_art(&name));
    }
}
