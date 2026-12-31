#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub const fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, right - left, bottom - top)
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn size(&self) -> Size {
        Size { width: self.width, height: self.height }
    }

    /// As in System.Drawing: only a rectangle that is all zero.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn has(&self, at: Point) -> bool {
        self.x <= at.x && at.x < self.right() && self.y <= at.y && at.y < self.bottom()
    }

    pub fn contains(&self, other: Rect) -> bool {
        self.x <= other.x && other.right() <= self.right() && self.y <= other.y && other.bottom() <= self.bottom()
    }

    pub fn intersects(&self, other: Rect) -> bool {
        other.x < self.right() && self.x < other.right() && other.y < self.bottom() && self.y < other.bottom()
    }

    pub fn inflate(&self, by: i32) -> Rect {
        Rect::new(self.x - by, self.y - by, self.width + 2 * by, self.height + 2 * by)
    }

    pub fn union(&self, other: Rect) -> Rect {
        Rect::from_edges(self.x.min(other.x), self.y.min(other.y), self.right().max(other.right()), self.bottom().max(other.bottom()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_belong_to_the_top_left_only() {
        let tile = Rect::new(10, 10, 5, 5);
        assert!(tile.has(Point { x: 10, y: 10 }) && !tile.has(Point { x: 15, y: 10 }));
        assert!(tile.contains(tile) && !tile.intersects(Rect::new(15, 10, 5, 5)));
        assert_eq!(tile.inflate(2), Rect::new(8, 8, 9, 9));
        assert_eq!(tile.union(Rect::new(0, 12, 1, 1)), Rect::new(0, 10, 15, 5));
    }
}
