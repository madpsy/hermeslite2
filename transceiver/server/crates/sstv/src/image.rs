//! An RGB picture, and fitting one to a mode's size (SSTV Next's image.c `image_resize`, imgio.c `img_fit`).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    /// RGB, row by row, 3 bytes a pixel.
    pub px: Vec<u8>,
}

impl Image {
    /// Black.
    pub fn new(w: usize, h: usize) -> Image {
        Image { w, h, px: vec![0; w * h * 3] }
    }

    /// Bilinear, to `w` × `h` (the same size: a copy).
    pub fn resize(&self, w: usize, h: usize) -> Image {
        let src = self;
        let mut dst = Image::new(w, h);
        if src.w == w && src.h == h {
            dst.px.copy_from_slice(&src.px);
            return dst;
        }
        for y in 0..h {
            let mut sy = (y as f64 + 0.5) * src.h as f64 / h as f64 - 0.5;
            if sy < 0.0 {
                sy = 0.0;
            }
            let y0 = sy as usize;
            let y1 = if y0 + 1 < src.h { y0 + 1 } else { y0 };
            let fy = sy - y0 as f64;
            for x in 0..w {
                let mut sx = (x as f64 + 0.5) * src.w as f64 / w as f64 - 0.5;
                if sx < 0.0 {
                    sx = 0.0;
                }
                let x0 = sx as usize;
                let x1 = if x0 + 1 < src.w { x0 + 1 } else { x0 };
                let fx = sx - x0 as f64;
                for c in 0..3 {
                    let a = src.px[(y0 * src.w + x0) * 3 + c] as f64;
                    let b = src.px[(y0 * src.w + x1) * 3 + c] as f64;
                    let d = src.px[(y1 * src.w + x0) * 3 + c] as f64;
                    let e = src.px[(y1 * src.w + x1) * 3 + c] as f64;
                    let v = (a * (1.0 - fx) + b * fx) * (1.0 - fy) + (d * (1.0 - fx) + e * fx) * fy;
                    dst.px[(y * w + x) * 3 + c] = (v + 0.5) as u8;
                }
            }
        }
        dst
    }

    /// The largest centred part of the picture with the target's shape, scaled to `w` × `h` (halved with a 2×2 box
    /// first while far larger, as bilinear alone would alias).
    pub fn fit(&self, w: usize, h: usize) -> Image {
        let src = self;
        let mut cw = src.w as i64;
        let mut ch = (src.w as f64 * h as f64 / w as f64 + 0.5) as i64;
        if ch > src.h as i64 {
            ch = src.h as i64;
            cw = (src.h as f64 * w as f64 / h as f64 + 0.5) as i64;
        }
        if cw > src.w as i64 {
            cw = src.w as i64;
        }
        let (cw, ch) = (cw as usize, ch as usize);
        let (x0, y0) = ((src.w - cw) / 2, (src.h - ch) / 2);
        let mut crop = Image::new(cw, ch);
        for y in 0..ch {
            let s = ((y + y0) * src.w + x0) * 3;
            crop.px[y * cw * 3..(y + 1) * cw * 3].copy_from_slice(&src.px[s..s + cw * 3]);
        }
        while crop.w >= 2 * w && crop.h >= 2 * h {
            let mut hf = Image::new(crop.w / 2, crop.h / 2);
            for y in 0..hf.h {
                for x in 0..hf.w {
                    for c in 0..3 {
                        let a = ((2 * y) * crop.w + 2 * x) * 3 + c;
                        let b = a + crop.w * 3;
                        let s = crop.px[a] as u32 + crop.px[a + 3] as u32 + crop.px[b] as u32 + crop.px[b + 3] as u32;
                        hf.px[(y * hf.w + x) * 3 + c] = ((s + 2) / 4) as u8;
                    }
                }
            }
            crop = hf;
        }
        crop.resize(w, h)
    }
}
