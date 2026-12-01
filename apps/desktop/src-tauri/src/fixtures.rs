// 固定夹具：优先登记 datasets/proto-photos/ 下的真实照片，
// 缺失时用固定种子的程序生成图补齐（至少一张约 24 MP）。
// 生成确定性：同一 LCG 种子 → 同一文件，可复跑。

use std::fs;
use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};

pub struct Fixture {
    pub id: String,
    pub path: PathBuf,
}

struct Lcg(u64);

impl Lcg {
    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn next_f64(&mut self) -> f64 {
        self.next_u32() as f64 / u32::MAX as f64
    }
}

fn smoothstep(t: f64) -> f64 {
    let c = t.clamp(0.0, 1.0);
    c * c * (3.0 - 2.0 * c)
}

fn grid_fixture(w: u32, h: u32) -> RgbImage {
    let mut img = RgbImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let g = ((x as f64 / w as f64) * 255.0).round() as u8;
        *px = Rgb([g, g, g]);
        if x % 64 == 0 || y % 64 == 0 {
            *px = Rgb([255, 0, 0]);
        }
        // 中央确定性灰阶楔形，便于人工核对细节
        if y > h / 3 && y < 2 * h / 3 && x > w / 3 && x < 2 * w / 3 {
            let v = (((x - w / 3) as f64) / ((w / 3) as f64) * 255.0).round() as u8;
            *px = Rgb([v, v, v]);
        }
    }
    img
}

fn landscape_fixture(w: u32, h: u32) -> RgbImage {
    let mut img = RgbImage::new(w, h);
    let mut rng = Lcg(0x5EED_1234_ABCD);
    let horizon = h as f64 * 0.62;
    for (x, y, px) in img.enumerate_pixels_mut() {
        let fy = y as f64;
        if fy < horizon {
            let t = fy / horizon;
            let r = (28.0 + 180.0 * t).round() as u8;
            let g = (66.0 + 150.0 * t).round() as u8;
            let b = (130.0 + 105.0 * t).round() as u8;
            *px = Rgb([r, g, b]);
        } else {
            let t = (fy - horizon) / (h as f64 - horizon);
            let hill = smoothstep(((x as f64 - w as f64 * 0.3) / (w as f64 * 0.5)).abs())
                * (1.0 - t)
                * 40.0;
            let noise = rng.next_f64() * 14.0;
            let r = (60.0 - 30.0 * t - hill + noise).clamp(0.0, 255.0) as u8;
            let g = (95.0 - 45.0 * t - hill + noise).clamp(0.0, 255.0) as u8;
            let b = (55.0 - 25.0 * t - hill + noise).clamp(0.0, 255.0) as u8;
            *px = Rgb([r, g, b]);
        }
    }
    img
}

fn urban_fixture(w: u32, h: u32) -> RgbImage {
    let mut img = RgbImage::new(w, h);
    let mut rng = Lcg(0xC0FF_EE01_1234);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let t = y as f64 / h as f64;
        let base = (140.0 - 70.0 * t).clamp(0.0, 255.0);
        let block = if (x / 120) % 3 == y / 120 % 3 {
            -30.0
        } else {
            0.0
        };
        let noise = rng.next_f64() * 10.0;
        let r = (base + 20.0 + block + noise).clamp(0.0, 255.0) as u8;
        let g = (base + block + noise).clamp(0.0, 255.0) as u8;
        let b = (base - 15.0 + block + noise).clamp(0.0, 255.0) as u8;
        *px = Rgb([r, g, b]);
    }
    img
}

const REAL_EXTS: [&str; 4] = ["jpg", "jpeg", "png", "tif"];

fn register_real_photos(dir: &Path, out: &mut Vec<Fixture>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| REAL_EXTS.contains(&e.to_lowercase().as_str()))
        })
        .collect();
    files.sort();
    for (i, path) in files.into_iter().take(3).enumerate() {
        out.push(Fixture {
            id: format!("real-{}", i + 1),
            path,
        });
    }
}

/// 确保夹具存在并返回登记列表。`root` 为 artifacts 夹具目录，
/// `user_dir` 为用户提供的真实照片目录（存在则优先）。
pub fn ensure_fixtures(root: &Path, user_dir: &Path) -> Vec<Fixture> {
    let mut out = Vec::new();
    register_real_photos(user_dir, &mut out);

    type FixtureGen = fn(u32, u32) -> RgbImage;
    let generated: [(&str, u32, u32, FixtureGen); 3] = [
        ("grid-1920x1080", 1920, 1080, grid_fixture),
        ("landscape-6000x4000", 6000, 4000, landscape_fixture),
        ("urban-2400x1600", 2400, 1600, urban_fixture),
    ];
    for (name, w, h, gen_fn) in generated {
        let path = root.join(format!("{name}.png"));
        if !path.exists() {
            let _ = fs::create_dir_all(root);
            let img = gen_fn(w, h);
            let _ = img.save(&path);
        }
        out.push(Fixture {
            id: name.to_string(),
            path,
        });
    }
    out
}
