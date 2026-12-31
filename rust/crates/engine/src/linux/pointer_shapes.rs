//! X11 gives away the picture of the pointer but not its name, so its shape is told from its outline and from the place in it
//! that points. An arrow when that is not clear.

use super::rfb::PointerImage;

pub fn shape_of(image: Option<&PointerImage>) -> &'static str {
    let Some(image) = image else { return "Arrow" };
    let is_solid = |&(x, y): &(i32, i32)| image.pixels[((y * image.width + x) * 4 + 3) as usize] != 0;
    let solid: Vec<(i32, i32)> = (0..image.height).flat_map(|y| (0..image.width).map(move |x| (x, y))).filter(is_solid).collect();
    let edges = |of: fn(&(i32, i32)) -> i32| solid.iter().map(of).min().zip(solid.iter().map(of).max());
    let (Some((left, right)), Some((top, bottom))) = (edges(|p| p.0), edges(|p| p.1)) else { return "Arrow" };
    let (width, height) = (f64::from(right - left + 1), f64::from(bottom - top + 1));
    if width < 4.0 || height < 4.0 {
        return "Arrow";
    }
    // Where it points, from 0 to 1 of its size.
    let (hot_x, hot_y) = (f64::from(image.hot_x - left) / (width - 1.0), f64::from(image.hot_y - top) / (height - 1.0));
    let count = |is: &dyn Fn(i32, i32) -> bool| solid.iter().filter(|p| is(p.0, p.1)).count() as f64;
    let row = |row: i32| count(&|_, y| y == row) / width;
    let column = |column: i32| count(&|x, _| x == column) / height;

    if hot_y < 0.2 && row(top) < 0.6 {
        return if (0.2..=0.75).contains(&hot_x) { "Hand" } else { "Arrow" };
    }
    // An arrow that points at a bar is one of a window's edge, at two bars one of its corner. A shadow can lie outside them.
    let on_left = (left..left + 3).any(|x| column(x) > 0.8);
    let on_right = (right - 2..=right).any(|x| column(x) > 0.8);
    let on_top = (top..top + 3).any(|y| row(y) > 0.8);
    let at_bottom = (bottom - 2..=bottom).any(|y| row(y) > 0.8);
    match (on_left, on_top, on_right, at_bottom) {
        (true, true, false, false) | (false, false, true, true) => return "SizeNWSE",
        (false, true, true, false) | (true, false, false, true) => return "SizeNESW",
        (true, false, false, false) | (false, false, true, false) => return "SizeWE",
        (false, true, false, false) | (false, false, false, true) => return "SizeNS",
        _ => {}
    }
    if (hot_x - 0.5).abs() > 0.15 || (hot_y - 0.5).abs() > 0.15 {
        return "Arrow";
    }
    if width < 0.8 * height {
        return if row(top) > 0.5 { "Text" } else { "SizeNS" };
    }
    if width > 1.25 * height {
        return "SizeWE";
    }
    let corner = |at_right: bool, at_bottom: bool| {
        let (from_side, from_end) = (move |x| if at_right { right - x } else { x - left }, move |y| if at_bottom { bottom - y } else { y - top });
        count(&|x, y| f64::from(from_side(x)) < width / 4.0 && f64::from(from_end(y)) < height / 4.0)
    };
    let (falling, rising) = (corner(false, false) + corner(true, true), corner(true, false) + corner(false, true));
    match () {
        () if falling > 2.0 * rising => "SizeNWSE",
        () if rising > 2.0 * falling => "SizeNESW",
        () => "Arrow",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The outlines are of real pointers: the first ones of the Adwaita theme, the "light" ones of a theme with plain double
    /// arrows.
    #[test]
    fn real_pointers_are_told_apart() {
        let all = include_str!("pointers.txt").replace('\r', "");
        let mut seen = 0;
        for pointer in all.split("\n\n") {
            let (head, rows) = pointer.trim_end().split_once('\n').unwrap();
            let head: Vec<&str> = head.split(' ').collect();
            let rows: Vec<&str> = rows.lines().collect();
            let pixels = rows.iter().flat_map(|row| row.bytes()).flat_map(|c| [0, 0, 0, if c == b'#' { 255 } else { 0 }]).collect();
            let (width, height) = (rows[0].len() as i32, rows.len() as i32);
            let image = PointerImage { width, height, hot_x: head[2].parse().unwrap(), hot_y: head[3].parse().unwrap(), pixels };
            assert_eq!(shape_of(Some(&image)), head[1], "{}", head[0]);
            seen += 1;
        }
        assert!(seen > 15);
        assert_eq!(shape_of(None), "Arrow");
        assert_eq!(shape_of(Some(&PointerImage { width: 2, height: 1, hot_x: 0, hot_y: 0, pixels: vec![0; 8] })), "Arrow");
    }
}
