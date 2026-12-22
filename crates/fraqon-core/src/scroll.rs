//! 滚动长截图：把一叠「滚动中抓到的帧」拼成一张长图。
//!
//! 每两帧之间只能靠画面自己找重叠：上一帧的**最后一条横带**在下一帧里
//! 出现在哪一行，那一行数就是重叠高度。找法是从上到下逐行比灰度差，
//! 先粗扫 4 行再在附近细找，避免每帧都跑满整张图。
//!
//! 不做透视校正、不做横向漂移修正：页面横着动了就判定为「接不上」，
//! 直接结束，比硬拼出一张错位的图强。

/// 拼接一帧的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    /// 接上了，新增这么多行。
    Appended(usize),
    /// 和上一帧一模一样（页面没动）。
    Duplicate,
    /// 找不到可信的重叠（页面横移、被弹窗遮住、换了内容）。
    Mismatch,
}

/// 比较用的横带高度（物理像素）。太薄容易被同一块纯色骗过去。
const BAND: usize = 96;
/// 每帧最多长到这么多行，防页面无限滚动把内存吃掉。
const MAX_ROWS: usize = 20_000;
/// 再长也不超过这么多字节：按 4 字节/像素算，96 MB 已经够一张极端长图了。
const MAX_BYTES: usize = 96 << 20;

/// 给定宽度下最多能留多少行。
pub fn max_rows(width: usize) -> usize {
    let by_bytes = MAX_BYTES / (width.max(1) * 4);
    MAX_ROWS.min(by_bytes)
}
/// 平均灰度差超过这个值就不认这块重叠。
const TOLERANCE: f32 = 7.0;

/// 逐帧累加的长图。
#[derive(Debug)]
pub struct Stitcher {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Stitcher {
    /// 用第一帧起头。
    pub fn new(width: usize, height: usize, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn finish(self) -> (usize, usize, Vec<u8>) {
        (self.width, self.height, self.rgba)
    }

    /// 不消费会话的快照，给 OCR / 直接保存用。
    pub fn snapshot(&self) -> (usize, usize, Vec<u8>) {
        (self.width, self.height, self.rgba.clone())
    }

    /// 追加一帧。尺寸不一致直接算接不上。
    pub fn push(&mut self, width: usize, height: usize, rgba: &[u8]) -> Merge {
        if width != self.width || height == 0 || rgba.len() != width * height * 4 {
            return Merge::Mismatch;
        }
        let Some(overlap) = self.find_overlap(height, rgba) else {
            return Merge::Mismatch;
        };
        if overlap >= height {
            return Merge::Duplicate;
        }
        let rows = height - overlap;
        let take = rows * self.width * 4;
        let src = &rgba[overlap * self.width * 4..overlap * self.width * 4 + take];
        // 重叠段留在上一帧那份上，只把后面真正的新行接过来：两边像素几乎
        // 一样，留旧的不影响，还能省掉一次覆盖写。
        self.rgba.extend_from_slice(src);
        self.height += rows;
        let limit = max_rows(self.width);
        if self.height > limit {
            self.height = limit;
            self.rgba.truncate(limit * self.width * 4);
        }
        Merge::Appended(rows)
    }

    /// 找上一帧尾部横带在下一帧里的位置，也就是重叠行数。
    ///
    /// 默认拿最后 96 行去比；如果选区底部有固定页脚/状态栏，这块行永远
    /// 不会跟下一页匹配，于是依次往上跳过 32/64/96 行再试。找到的最优点
    /// 会换算回真正的重叠行数。
    fn find_overlap(&self, height: usize, next: &[u8]) -> Option<usize> {
        if self.height < BAND || height < BAND {
            return None;
        }
        let max_overlap = height.min(self.height);
        if max_overlap <= BAND {
            return None;
        }
        let min_overlap = ((height as f32) * 0.06) as usize;
        let mut best = (f32::MAX, 0usize);
        for skip in [0usize, 32, 64, 96] {
            if self.height < skip + BAND {
                continue;
            }
            let band_top = self.height - skip - BAND;
            if band_is_flat(&self.rgba, band_top, BAND, self.width) {
                continue;
            }
            let max_at = max_overlap.saturating_sub(skip);
            let min_at = min_overlap.saturating_sub(skip).max(BAND);
            if max_at < min_at {
                continue;
            }
            // 粗扫步长 4，最优点附近再逐行细找。
            let mut local = (f32::MAX, 0usize);
            let mut scan = BAND;
            while scan <= max_at {
                if scan < min_at {
                    scan += 4;
                    continue;
                }
                let score = self.score_band(band_top, scan, BAND, next);
                if score < local.0 {
                    local = (score, scan);
                }
                scan += 4;
            }
            for probe in local.1.saturating_sub(4)..=(local.1 + 4).min(max_at) {
                if probe < min_at {
                    continue;
                }
                let score = self.score_band(band_top, probe, BAND, next);
                if score < local.0 {
                    local = (score, probe);
                }
            }
            if local.0 < best.0 {
                best = (local.0, local.1 + skip);
            }
        }
        if best.0 <= TOLERANCE {
            Some(best.1)
        } else {
            None
        }
    }

    /// 上一帧的尾部横带 vs 下一帧「以 `at` 结尾」那条横带的平均灰度差。
    ///
    /// 列方向隔 4 个像素采样、行方向隔 2 行采样，512 × 40 的带一次不到
    /// 万次比较，放在 200 ms 的抓帧节奏里完全不占时间。
    fn score_band(&self, band_top: usize, at: usize, band: usize, next: &[u8]) -> f32 {
        let start = at - band;
        let mut sum = 0.0f32;
        let mut count = 0.0f32;
        let mut row = 0;
        while row < band {
            let a = (band_top + row) * self.width * 4;
            let b = (start + row) * self.width * 4;
            let mut col = 0;
            while col < self.width {
                let pa = a + col * 4;
                let pb = b + col * 4;
                let ga = 0.299 * f32::from(self.rgba[pa])
                    + 0.587 * f32::from(self.rgba[pa + 1])
                    + 0.114 * f32::from(self.rgba[pa + 2]);
                let gb = 0.299 * f32::from(next[pb])
                    + 0.587 * f32::from(next[pb + 1])
                    + 0.114 * f32::from(next[pb + 2]);
                sum += (ga - gb).abs();
                count += 1.0;
                col += 4;
            }
            row += 2;
        }
        if count <= 0.0 {
            return f32::MAX;
        }
        sum / count
    }
}

/// 这条横带是否几乎没内容（灰度方差极小）。只看每 4 列、每 2 行，够用。
fn band_is_flat(rgba: &[u8], top: usize, rows: usize, width: usize) -> bool {
    let mut min = 255.0f32;
    let mut max = 0.0f32;
    for row in (0..rows).step_by(2) {
        let base = (top + row) * width * 4;
        for col in (0..width).step_by(4) {
            let p = base + col * 4;
            let g = 0.299 * f32::from(rgba[p])
                + 0.587 * f32::from(rgba[p + 1])
                + 0.114 * f32::from(rgba[p + 2]);
            min = min.min(g);
            max = max.max(g);
        }
    }
    max - min < 3.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一张「内容随行号变化」的图：颜色分成若干色块，滚动就能看出错位。
    fn page(width: usize, height: usize, top_row: usize) -> Vec<u8> {
        let mut rgba = vec![0u8; width * height * 4];
        for y in 0..height {
            let global = top_row + y;
            // 每行一个稳定的颜色；再叠一条 8 行周期的小格，避免纯色行骗过比较。
            let base = (global % 97) as u8 * 2;
            let stripe = if (global / 8).is_multiple_of(2) {
                40
            } else {
                0
            };
            for x in 0..width {
                let i = (y * width + x) * 4;
                rgba[i] = base.wrapping_add(stripe);
                rgba[i + 1] = base.saturating_mul(3).wrapping_add((x % 7) as u8 * 5);
                rgba[i + 2] = (global % 53) as u8 * 4;
                rgba[i + 3] = 255;
            }
        }
        rgba
    }

    #[test]
    fn stitches_two_frames_with_overlap() {
        let width = 32;
        let height = 300;
        let first = page(width, height, 0);
        let mut stitcher = Stitcher::new(width, height, first);
        // 第二帧向下滚了 20 行：内容从 20 开始，和第一帧尾部重叠 40 行。
        let second = page(width, height, 60);
        let merged = stitcher.push(width, height, &second);
        assert_eq!(merged, Merge::Appended(60));
        assert_eq!(stitcher.height(), 360);
        let (w, h, rgba) = stitcher.finish();
        assert_eq!((w, h), (32, 360));
        // 拼出来的第 300 行必须等于原页面第 300 行。
        let y = 300;
        let row = page(width, 301, 0)[y * width * 4..][..width * 4].to_vec();
        assert_eq!(&rgba[y * width * 4..][..width * 4], row.as_slice());
    }

    #[test]
    fn identical_frame_is_duplicate() {
        let width = 32;
        let height = 300;
        let first = page(width, height, 0);
        let mut stitcher = Stitcher::new(width, height, first.clone());
        assert_eq!(stitcher.push(width, height, &first), Merge::Duplicate);
        assert_eq!(stitcher.height(), 300);
    }

    #[test]
    fn unrelated_content_is_mismatch() {
        let width = 32;
        let height = 300;
        let mut stitcher = Stitcher::new(width, height, page(width, height, 0));
        let mut noise = vec![0u8; width * height * 4];
        for (i, byte) in noise.iter_mut().enumerate() {
            *byte = (i as u8).wrapping_mul(37) | 255;
        }
        assert_eq!(stitcher.push(width, height, &noise), Merge::Mismatch);
    }

    #[test]
    fn different_width_is_mismatch() {
        let mut stitcher = Stitcher::new(32, 300, page(32, 300, 0));
        assert_eq!(stitcher.push(40, 300, &page(40, 300, 0)), Merge::Mismatch);
    }
}
