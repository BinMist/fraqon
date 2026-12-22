fn main() {
    let pid: i32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let y: f32 = std::env::args().nth(2).unwrap().parse().unwrap();
    let f: f64 = std::env::args().nth(3).unwrap().parse().unwrap();
    println!(
        "ok={}",
        fraqon_platform::ax_set_scroll_fraction(pid, 750.0, y, f)
    );
}
