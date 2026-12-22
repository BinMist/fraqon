//! 多屏选区对齐探针：整屏帧与「同位置小选区」逐像素对齐，量出偏移是否 ≤1 px。
//!
//! 选了同一块内容的两条路径（整屏 vs 选区），把选区帧在整屏帧里滑 -3..3 像素
//! 找最佳匹配。理论偏移来自 `round(roi * scale)`，实测偏移与它差 ≤1 px 才算过。
//!
//! 用法：`cargo run --release -p fraqon-capture-mac --example region_probe`

use fraqon_capture::ScreenCapture;
use fraqon_capture_mac::MacCapture;
use fraqon_core::geometry::Rect;

/// 在 `full` 里找 `patch` 的最佳左上角，搜索半径 `radius` 像素。
fn best_offset(
    full: &[u8],
    fw: usize,
    patch: &[u8],
    pw: usize,
    ph: usize,
    want: (i64, i64),
    radius: i64,
) -> (i64, i64, f64) {
    let mut best = (want.0, want.1, f64::MAX);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let x = want.0 + dx;
            let y = want.1 + dy;
            if x < 0 || y < 0 {
                continue;
            }
            let mut sum = 0.0;
            let mut count = 0.0;
            // 抽样比对：每 4 像素取一点，够定偏移又不慢。
            for row in (0..ph).step_by(4) {
                for col in (0..pw).step_by(4) {
                    let sx = (x as usize) + col;
                    let sy = (y as usize) + row;
                    let fx = sy * fw + sx;
                    if fx * 4 + 3 >= full.len() {
                        continue;
                    }
                    let pi = (row * pw + col) * 4;
                    let mut d = 0.0;
                    for c in 0..3 {
                        d += (f64::from(full[fx * 4 + c]) - f64::from(patch[pi + c])).abs();
                    }
                    sum += d;
                    count += 3.0;
                }
            }
            if count == 0.0 {
                continue;
            }
            let mean = sum / count;
            if mean < best.2 {
                best = (x, y, mean);
            }
        }
    }
    best
}

fn main() {
    let capture = MacCapture::new().expect("构造 MacCapture 失败");
    println!("显示器 {} 个", capture.display_count());
    let mut worst = 0i64;
    let mut size_failed = false;

    for index in 0..capture.display_count() {
        let info = capture.display_info(index).expect("显示器信息");
        println!(
            "\n== [{index}] id={} {:.0}×{:.0} 点 @{:.0}x 原点 {:?} ==",
            info.display_id, info.points.width, info.points.height, info.scale, info.origin
        );
        let full = capture.grab_display(index).expect("整屏抓取失败");
        let fw = full.size.width as usize;
        println!("整屏 {}×{}", fw, full.size.height as usize);

        // 选区故意取半点，逼出 round 的取舍；尺寸也取奇数点。
        for (label, roi) in [
            ("整数点 200×150", Rect::new(100.0, 80.0, 200.0, 150.0)),
            ("半点 200×150", Rect::new(100.5, 80.5, 200.0, 150.0)),
            ("奇数点 199×149", Rect::new(99.0, 79.0, 199.0, 149.0)),
        ] {
            let frame = match capture.grab_region_with_timing(index, roi) {
                Ok((frame, _)) => frame,
                Err(err) => {
                    println!("  {label}: 抓取失败（{err}），跳过");
                    continue;
                }
            };
            let pw = frame.size.width as usize;
            let ph = frame.size.height as usize;
            let want = (
                (roi.left() * info.scale).round() as i64,
                (roi.top() * info.scale).round() as i64,
            );
            let expect_px = (
                ((roi.right() - roi.left()) * info.scale).round() as i64,
                ((roi.bottom() - roi.top()) * info.scale).round() as i64,
            );
            let size_ok = (pw as i64, ph as i64) == expect_px;
            let (bx, by, err) =
                best_offset(&frame_rgba(&full), fw, &frame_rgba(&frame), pw, ph, want, 3);
            let shift = ((bx - want.0).abs()).max((by - want.1).abs());
            if size_ok {
                worst = worst.max(shift);
            } else {
                size_failed = true;
            }
            println!(
                "  {label}: {}×{}（期望 {}×{} {}）· 理论偏移 {:?} · 实测 {:?} · 偏移 {} px · 平均色差 {:.1}",
                pw,
                ph,
                expect_px.0,
                expect_px.1,
                if size_ok { "✓" } else { "✗" },
                want,
                (bx, by),
                shift,
                err
            );
        }
    }

    println!(
        "\n最差偏移 {worst} px（验收：≤1 px）{}",
        if size_failed {
            "，且有选区尺寸对不上"
        } else {
            ""
        }
    );
    if size_failed || worst > 1 {
        std::process::exit(1);
    }
}

fn frame_rgba(frame: &fraqon_capture::Frame) -> Vec<u8> {
    frame.rgba.to_vec()
}
