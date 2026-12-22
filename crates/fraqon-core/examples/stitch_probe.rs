//! 用真机 dump 的帧回放拼接，确认合并结果（只在排障时用）。
use fraqon_core::scroll::Stitcher;

fn main() {
    let w: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let h: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut stitch: Option<Stitcher> = None;
    let mut step = 0;
    loop {
        let path = format!("/tmp/f18-frame-{step}.raw");
        let Ok(rgba) = std::fs::read(&path) else {
            break;
        };
        match stitch.as_mut() {
            None => stitch = Some(Stitcher::new(w, h, rgba)),
            Some(s) => println!("{step}: {:?}", s.push(w, h, &rgba)),
        }
        step += 1;
    }
    if let Some(s) = stitch {
        println!("final {}×{}", s.width(), s.height());
    }
}
