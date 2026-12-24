//! Fits photos into rows of even height that fill the width, each in its own
//! shape. Only arithmetic.

use std::ops::Range;

#[derive(Debug, PartialEq)]
pub struct Row {
    pub items: Range<usize>,
    pub widths: Vec<i32>,
    pub height: i32,
}

/// `shapes` are width / height, `tall` the height to aim for.
pub fn justify(shapes: &[f64], width: i32, tall: f64, gap: i32) -> Vec<Row> {
    let shape = |i: usize| shapes[i].clamp(0.4, 4.0);
    let mut rows = Vec::new();
    let mut start = 0;
    while start < shapes.len() {
        let (mut end, mut used, mut sum) = (start, 0.0, 0.0);
        while end < shapes.len() {
            let more = shape(end) * tall + if end > start { f64::from(gap) } else { 0.0 };
            if end > start && used + more > f64::from(width) {
                break;
            }
            used += more;
            sum += shape(end);
            end += 1;
        }
        let gaps = gap * (end - start - 1) as i32;
        let fill = f64::from((width - gaps).max(1)) / sum;
        // The last row isn't stretched, and none grows out of proportion.
        let height = if end == shapes.len() { fill.min(tall) } else { fill.min(tall * 1.8) };
        let mut widths: Vec<i32> = (start..end).map(|i| (shape(i) * height).floor() as i32).collect();
        if height == fill {
            // What rounding left over, a pixel each.
            let mut left = width - gaps - widths.iter().sum::<i32>();
            for w in widths.iter_mut() {
                if left > 0 {
                    *w += 1;
                    left -= 1;
                }
            }
        }
        rows.push(Row { items: start..end, widths, height: height.round().max(1.0) as i32 });
        start = end;
    }
    rows
}

/// Same-size boxes in columns.
pub fn columns(count: usize, across: usize, width: i32, height: i32) -> Vec<Row> {
    (0..count)
        .step_by(across)
        .map(|s| {
            let items = s..(s + across).min(count);
            Row { widths: vec![width; items.len()], items, height }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_rows_fill_the_width_exactly() {
        let shapes: Vec<f64> = (0..200).map(|i| [1.5, 0.667, 1.0, 1.778, 0.5, 9.0][i * 7 % 6]).collect();
        for width in [360, 801, 1003, 1920] {
            let rows = justify(&shapes, width, 172.0, 4);
            assert_eq!(rows.iter().map(|r| r.items.len()).sum::<usize>(), 200);
            for r in &rows[..rows.len() - 1] {
                let w = r.widths.iter().sum::<i32>() + 4 * (r.widths.len() as i32 - 1);
                assert!(w == width || (w < width && r.height >= 309), "{w} in {width}: {r:?}");
            }
        }
    }

    #[test]
    fn the_last_row_keeps_its_height() {
        let rows = justify(&[1.0], 1000, 172.0, 4);
        assert_eq!((rows[0].height, rows[0].widths[0]), (172, 172));
        assert!(justify(&[], 1000, 172.0, 4).is_empty());
    }

    #[test]
    fn columns_wrap() {
        let c = columns(7, 3, 100, 100);
        assert_eq!((c.len(), c[2].items.clone()), (3, 6..7));
    }
}
