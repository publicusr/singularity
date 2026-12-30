//! A layer of braille dots, 2 × 4 a cell, put on the screen in one colour a cell. The thin-line pictures (the osc, the
//! contour map, the patch bay's cable) are drawn with it.

use crate::theme::Rgb;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// The bit of the dot at column `x` and row `y` of its cell.
const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

#[derive(Default)]
pub struct Dots {
    /// cells across and down
    w: usize,
    h: usize,
    cells: Vec<u8>,
}

impl Dots {
    /// Empty, for a picture the size of `r`.
    pub fn clear(&mut self, r: Rect) {
        (self.w, self.h) = (r.width as usize, r.height as usize);
        self.cells.clear();
        self.cells.resize(self.w * self.h, 0);
    }

    /// Light the dot at `x`, `y` (outside the picture: nothing).
    pub fn set(&mut self, x: usize, y: usize) {
        if x < self.w * 2 && y < self.h * 4 {
            self.cells[y / 4 * self.w + x / 2] |= BITS[y % 4][x % 2];
        }
    }

    /// The dots `from..=to` of column `x`.
    pub fn column(&mut self, x: usize, from: usize, to: usize) {
        for y in from..=to {
            self.set(x, y);
        }
    }

    /// A joined line: `ys` has its row for each column. A steep piece is a run of dots, none lit twice.
    pub fn line(&mut self, ys: impl IntoIterator<Item = usize>) {
        let mut last = None;
        for (x, y) in ys.into_iter().enumerate() {
            let p = last.replace(y).unwrap_or(y);
            let (a, b) = if p < y { (p + 1, y) } else if p > y { (y, p - 1) } else { (y, y) };
            self.column(x, a, b);
        }
    }

    pub fn cell(&self, cx: usize, cy: usize) -> u8 {
        self.cells[cy * self.w + cx]
    }

    /// Put the lit cells on the screen at `r`, each in the colour `of` its place (column, row). A cell this layer
    /// touches is its own: what an earlier layer had there goes.
    pub fn put(&self, buf: &mut Buffer, r: Rect, mut of: impl FnMut(usize, usize) -> Rgb) {
        for cy in 0..self.h {
            for cx in 0..self.w {
                let bits = self.cells[cy * self.w + cx];
                if bits != 0 {
                    braille(buf, r, cx, cy, bits, of(cx, cy));
                }
            }
        }
    }
}

/// One braille cell of the picture at `r`.
pub fn braille(buf: &mut Buffer, r: Rect, cx: usize, cy: usize, bits: u8, c: Rgb) {
    if let Some(cell) = buf.cell_mut((r.x + cx as u16, r.y + cy as u16)) {
        cell.set_char(char::from_u32(0x2800 + bits as u32).unwrap_or(' ')).set_fg(c.color());
    }
}

/// The bit of the dot at `x`, `y` in its cell.
pub fn bit(x: usize, y: usize) -> u8 {
    BITS[y % 4][x % 2]
}
