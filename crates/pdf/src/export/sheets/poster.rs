//! A poster's grid of overlapping sheets, ordered across each row and then down.
//! `craft_pages::poster` replaces this file once a pinned craft-libs has craft-libs#10663.
//! Dimensions are in points after scaling, with offsets measured from the artwork's top left.

/// The grid for one poster or artboard. Each sheet shows a full tile including its overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosterGrid {
    /// Number of tiles across the artwork.
    pub columns: usize,
    /// Number of rows down the artwork.
    pub rows: usize,
    first: [f64; 2],
    step: [f64; 2],
}

/// Why a poster cannot be laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosterError {
    /// Invalid dimensions or grid origin.
    Geometry,
    /// The overlap must be nonnegative and smaller than half the shorter tile edge.
    Overlap,
    /// The poster would exceed the caller's sheet limit.
    SheetLimit,
}

/// The share of a step an artwork may pass a whole number of tiles by before it needs one more. Sizes that fit exactly
/// can come out a rounding error too long.
const EPS: f64 = 1e-6;

impl PosterGrid {
    /// Cover an artwork of `extent` with sheets of printable size `tile`. If supplied,
    /// `origin` anchors the grid to a point on the artwork instead of its top-left corner.
    /// An artwork that passes a whole number of tiles by less than a millionth of a step gets no
    /// further tile.
    /// The limit applies to this poster, before any individual sheets are selected.
    pub fn new(extent: [f64; 2], tile: [f64; 2], overlap: f64, origin: Option<[f64; 2]>, limit: usize) -> Result<Self, PosterError> {
        if tile.iter().any(|v| !v.is_finite() || *v <= 0.0)
            || extent.iter().any(|v| v.is_nan() || *v < 0.0)
            || origin.is_some_and(|p| p.iter().any(|v| !v.is_finite()))
        {
            return Err(PosterError::Geometry);
        }
        if !overlap.is_finite() || overlap < 0.0 || overlap * 2.0 >= tile[0].min(tile[1]) {
            return Err(PosterError::Overlap);
        }
        let step = tile.map(|v| v - overlap);
        let axis = |i: usize| {
            let (first, count) = if let Some(point) = origin {
                // Translating the grid by whole steps doesn't move any printable window.
                // Reduce large ruler origins before computing indices to avoid cancellation.
                let anchor = point[i].rem_euclid(step[i]);
                let first = ((overlap - tile[i] - anchor) / step[i] + EPS).floor() + 1.0;
                let last = ((extent[i] - overlap - anchor) / step[i] - EPS).ceil() - 1.0;
                (anchor + first * step[i], last - first + 1.0)
            } else {
                (0.0, ((extent[i] - overlap) / step[i] - EPS).ceil())
            };
            let count = count.max(1.0);
            if !first.is_finite() || !count.is_finite() || count >= usize::MAX as f64 {
                return Err(PosterError::SheetLimit);
            }
            Ok((first, count as usize))
        };
        let (x, columns) = axis(0)?;
        let (y, rows) = axis(1)?;
        if columns.checked_mul(rows).is_none_or(|n| n > limit) {
            return Err(PosterError::SheetLimit);
        }
        Ok(Self { columns, rows, first: [x, y], step })
    }

    /// Cover an artwork as [`PosterGrid::new`] does from its top-left corner, with the same number of
    /// tiles but with their overlap lengthened so that the last column and row end at the artwork's
    /// right and bottom edges. `overlap` is the least overlap, to within a millionth of a step. Each
    /// direction gets its own: the tile's side less the distance between two neighbours' offsets. A
    /// direction with one tile keeps it at the artwork's edge.
    pub fn justified(extent: [f64; 2], tile: [f64; 2], overlap: f64, limit: usize) -> Result<Self, PosterError> {
        let mut grid = Self::new(extent, tile, overlap, None, limit)?;
        for (axis, count) in [grid.columns, grid.rows].into_iter().enumerate() {
            if count > 1 {
                grid.step[axis] = (extent[axis] - tile[axis]) / (count - 1) as f64;
            }
        }
        Ok(grid)
    }

    /// The left and top of the tile at this column and row, counted from zero.
    pub fn offset(&self, column: usize, row: usize) -> [f64; 2] {
        [self.first[0] + column as f64 * self.step[0], self.first[1] + row as f64 * self.step[1]]
    }
}

#[cfg(test)]
mod tests {
    use super::{PosterError, PosterGrid};

    #[test]
    fn exact_edges_overlap_and_offset_origin_select_the_expected_poster_sheets() {
        let grid = PosterGrid::new([280.0, 100.0], [100.0; 2], 10.0, None, 3).unwrap();
        assert_eq!((grid.columns, grid.rows), (3, 1));
        assert_eq!(grid.offset(2, 0), [180.0, 0.0]);
        for x in [-8955.0, 45.0, 9045.0] {
            let grid = PosterGrid::new([280.0, 190.0], [100.0; 2], 10.0, Some([x, 0.0]), 8).unwrap();
            assert_eq!((grid.columns, grid.rows), (4, 2));
            assert_eq!(grid.offset(0, 0), [-45.0, 0.0]);
            assert_eq!(grid.offset(3, 1), [225.0, 90.0]);
        }
    }

    #[test]
    fn an_artwork_that_fits_a_number_of_tiles_exactly_gets_no_more() {
        for tile in [595.276, 841.89, 612.0] {
            for overlap in [0.0, 28.35, 36.0] {
                for count in 1..=12 {
                    let extent = count as f64 * (tile - overlap) + overlap;
                    // The same size worked out another way, and a rounding error either side.
                    for extent in [extent, extent / 100.0 * 100.0, extent.next_up(), extent.next_down()] {
                        let grid = |g: Result<PosterGrid, _>| g.map(|g| (g.columns, g.rows));
                        assert_eq!(
                            grid(PosterGrid::new([extent, tile], [tile; 2], overlap, None, 1024)),
                            Ok((count, 1)),
                            "{extent} {tile} {overlap}"
                        );
                        assert_eq!(grid(PosterGrid::justified([extent, tile], [tile; 2], overlap, 1024)), Ok((count, 1)));
                    }
                }
            }
        }
        // A size that needs one more tile still gets it.
        assert_eq!(PosterGrid::new([612.01, 612.0], [612.0; 2], 0.0, None, 1024).unwrap().columns, 2);
    }

    #[test]
    fn justified_tiles_end_at_the_artwork_edges_and_overlap_by_at_least_the_minimum() {
        const NEAR: f64 = 1e-6;
        let tile = [612.0, 792.0];
        // One tile, exactly one tile, just over one, exact and partly used last tiles, and many.
        for extent in [[300.0, 400.0], tile, [612.5, 800.0], [1188.0, 1548.0], [841.89, 1190.55], [6000.0, 700.0]] {
            for overlap in [0.0, 36.0, 300.0] {
                let plain = PosterGrid::new(extent, tile, overlap, None, 1024).unwrap();
                let grid = PosterGrid::justified(extent, tile, overlap, 1024).unwrap();
                assert_eq!((grid.columns, grid.rows), (plain.columns, plain.rows));
                assert_eq!(grid.offset(0, 0), [0.0; 2]);
                let last = grid.offset(grid.columns - 1, grid.rows - 1);
                let next = grid.offset(1, 1);
                for (axis, count) in [grid.columns, grid.rows].into_iter().enumerate() {
                    if count == 1 {
                        assert!(extent[axis] <= tile[axis]);
                    } else {
                        assert!((last[axis] + tile[axis] - extent[axis]).abs() < NEAR);
                        assert!(next[axis] > 0.0 && tile[axis] - next[axis] >= overlap - NEAR);
                    }
                }
            }
        }
        let refused = |extent, overlap| PosterGrid::justified(extent, [100.0; 2], overlap, 1024).unwrap_err();
        assert_eq!(refused([f64::NAN, 100.0], 0.0), PosterError::Geometry);
        assert_eq!(refused([100.0; 2], f64::NAN), PosterError::Overlap);
        assert_eq!(refused([f64::INFINITY, 100.0], 0.0), PosterError::SheetLimit);
    }

    #[test]
    fn reject_invalid_and_oversized_posters_before_allocating_sheets() {
        let plan = |extent, overlap, limit| PosterGrid::new(extent, [100.0; 2], overlap, None, limit);
        assert_eq!(plan([3200.0; 2], 0.0, 1024).unwrap().rows, 32);
        assert_eq!(plan([3200.0; 2], 0.0, 1000), Err(PosterError::SheetLimit));
        assert_eq!(plan([f64::MAX; 2], 0.0, 1024), Err(PosterError::SheetLimit));
        assert_eq!(plan([f64::INFINITY, 100.0], 0.0, 1024), Err(PosterError::SheetLimit));
        assert_eq!(plan([100.0; 2], 50.0, 1024), Err(PosterError::Overlap));
        assert_eq!(plan([f64::NAN, 100.0], 0.0, 1024), Err(PosterError::Geometry));
    }
}
