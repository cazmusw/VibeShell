//! Geometry of the horizontal backdrop in its own logical coordinates.

pub(crate) const BOTTOM_ROOM: i32 = 8;
pub(crate) const ATTENTION_ROOM: i32 = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Ends {
    pub leading: f32,
    pub trailing: f32,
}

impl Ends {
    pub fn bounded(leading: f32, trailing: f32, left_room: f32, right_room: f32) -> Self {
        Self {
            leading: leading.clamp(0., left_room.max(0.)),
            trailing: trailing.clamp(0., right_room.max(0.)),
        }
    }

    pub fn span(self, width: f32) -> f32 {
        1. + (self.leading + self.trailing) / width.max(1.)
    }

    pub fn shift(self) -> f32 {
        (self.trailing - self.leading) / 2.
    }

    pub fn inset_distance(self, width: f32, radius: f32, left: f32, right: f32) -> f32 {
        let cap_scale = if width - 2. * radius > 0.0001 {
            1.
        } else {
            self.span(width)
        };
        (left + self.leading).min(width + self.trailing - right) / cap_scale
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tile {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Profile {
    pub center: f32,
    pub radius: f32,
    pub amount: f32,
    pub peak: f32,
    pub top_room: f32,
    pub bottom_room: f32,
    pub corner_radius: f32,
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Section {
    pub above: f32,
    pub below: f32,
}

pub(crate) fn rounded_inset(distance: f32, radius: f32) -> f32 {
    let distance = distance.clamp(0., radius);
    radius
        - (radius * radius - (radius - distance).powi(2))
            .max(0.)
            .sqrt()
}

impl Section {
    pub fn scale(self, height: f32) -> f32 {
        (height + self.above + self.below) / height.max(1.)
    }

    pub fn painted_cross(self, height: f32, inset: f32) -> (f32, f32) {
        let inset = inset * self.scale(height);
        (-self.above + inset, height + self.below - inset)
    }

    pub fn input_cross(self, height: f32, inset: f32) -> (f32, f32) {
        // There is no separate static-body union for a deformed contour.
        // Its rounded upper corner may contract when only the lower edge grows.
        self.painted_cross(height, inset)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cross {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The same polygon is used for painting and conservative native input.
#[derive(Debug)]
pub(crate) struct Outline(Vec<Cross>);
impl Outline {
    pub fn points(&self) -> &[Cross] {
        &self.0
    }

    pub fn cross_at(&self, x: f32) -> Option<(f32, f32)> {
        let first = *self.0.first()?;
        let last = *self.0.last()?;
        if x < first.x || x > last.x {
            return None;
        }
        let i = self.0.partition_point(|p| p.x < x);
        if i == 0 {
            return Some((first.top, first.bottom));
        }
        let a = self.0[i - 1];
        let b = self.0[i.min(self.0.len() - 1)];
        let t = if b.x > a.x {
            (x - a.x) / (b.x - a.x)
        } else {
            0.
        };
        Some((
            a.top + (b.top - a.top) * t,
            a.bottom + (b.bottom - a.bottom) * t,
        ))
    }
}

// One crest for the whole group. Fit its shoulders to the outer corners
// of the enlarged icons instead of joining flat rectangles with short ramps.
struct Crest {
    center: f32,
    radius: f32,
    rise: f32,
}

impl Crest {
    fn at(&self, x: f32) -> f32 {
        let t = ((x - self.center).abs() / self.radius.max(1.)).min(1.);
        self.rise * (1. - t.powi(3)).powi(2)
    }
}

impl Profile {
    fn crest(&self, height: f32) -> Crest {
        let background = height * self.peak;
        let mut rise = background;
        let mut weight = background.powi(3);
        let mut sum = self.center * weight;
        for tile in &self.tiles {
            let lift = (4. - tile.top).max(0.);
            rise = rise.max(lift);
            weight += lift.powi(3);
            sum += (tile.left + tile.right) * 0.5 * lift.powi(3);
        }
        let center = if weight > 0. {
            sum / weight
        } else {
            self.center
        };
        let mut radius = self.radius;
        for tile in &self.tiles {
            // Invert the crest at the required height, leaving a pixel
            // of rim at both corners and the remaining padding at the apex.
            // Ease a neighbour into the fit before it crosses the plate,
            // so its entire width never appears in a single frame.
            let influence = (1. - tile.top / 4.).clamp(0., 1.);
            if influence > 0. {
                let required = (1. - tile.top).max(0.);
                let t = (1. - (required / rise).sqrt()).cbrt();
                let extent = (center - tile.left).max(tile.right - center);
                radius = radius.max(extent * influence / t);
            }
        }
        Crest {
            center,
            radius,
            rise,
        }
    }

    pub fn idle(corner_radius: f32) -> Self {
        Self {
            center: 0.,
            radius: 0.,
            amount: 0.,
            peak: 0.,
            top_room: 0.,
            bottom_room: 0.,
            corner_radius,
            tiles: Vec::new(),
        }
    }

    pub fn outline(&self, width: f32, height: f32, ends: Ends) -> Outline {
        if width <= 0. || height <= 0. {
            return Outline(Vec::new());
        }
        let radius = self.corner_radius.min(width / 2.).min(height / 2.);
        let start = -ends.leading;
        let end = width + ends.trailing;
        // A single continuous polygon: independently clipped render nodes
        // must never meet at the interior boundaries of this silhouette.
        // Sample rounded caps relative to their own endpoints, so the exact
        // distant cap is unchanged when only its opposite side extends.
        let cap_scale = if width - 2. * radius > 0.0001 {
            1.
        } else {
            ends.span(width)
        };
        let cap = radius * cap_scale;
        let join = cap.min(((end - start) * 0.5 - cap).max(0.));
        let mut xs = vec![start, start + cap, end - cap, end];
        for i in 1..(cap * 4.).ceil() as i32 {
            let distance = i as f32 * 0.25;
            if distance < cap {
                xs.extend([start + distance, end - distance]);
            }
        }
        // The circular end moves as a unit. Ease into the lens with a
        // horizontal tangent so no tile can push a spur out of the corner.
        let cap_sample = |x: f32| {
            let left = start + cap;
            let right = (end - cap).max(left);
            let x = x.clamp(left, right);
            let d = (x - left).min(right - x);
            if d >= join {
                return x;
            }
            let delta = d * (1. - d / join).powi(2);
            if x - left < right - x {
                x - delta
            } else {
                x + delta
            }
        };
        // Only the local deformation needs subpixel sampling; the other
        // straight sections need just their two endpoints.
        let crest = self.crest(height);
        let (from, to) = self.affected_range();
        let from = from.min(crest.center - crest.radius) - join;
        let to = to.max(crest.center + crest.radius) + join;
        let from = from.clamp(start, end);
        let to = to.clamp(from, end);
        xs.extend([from, to]);
        for i in (from * 2.).floor() as i32..=(to * 2.).ceil() as i32 {
            let x = i as f32 * 0.5;
            if x > from && x < to {
                xs.push(x);
            }
        }
        xs.sort_by(f32::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 0.00001);
        Outline(
            xs.into_iter()
                .map(|x| {
                    let inset = rounded_inset(ends.inset_distance(width, radius, x, x), radius);
                    let sample = cap_sample(x);
                    let section = self.sample(sample, sample, height, &crest);
                    let (top, bottom) = section.input_cross(height, inset);
                    Cross { x, top, bottom }
                })
                .collect(),
        )
    }

    #[cfg(test)]
    fn section(&self, p: f32, q: f32, height: f32) -> Section {
        self.sample(p, q, height, &self.crest(height))
    }

    fn sample(&self, p: f32, q: f32, height: f32, crest: &Crest) -> Section {
        let distance = ((p + q) * 0.5 - self.center).abs();
        let f = (distance / self.radius.max(1.)).min(1.);
        let kernel = (1. - f * f).powi(2);
        let above = if self.tiles.is_empty() {
            height * self.peak * kernel
        } else {
            crest.at((p + q) * 0.5)
        };
        let mut below = self.bottom_room * self.amount * kernel;
        for tile in &self.tiles {
            // Guarantee the entire painted tile, not merely its centre. Ease
            // back to the original plate outside the tile's two shoulders.
            let distance = (tile.left - q).max(p - tile.right).max(0.);
            let shoulder = ((tile.right - tile.left) * 0.25).clamp(8., 32.);
            let t = (1. - distance / shoulder).clamp(0., 1.);
            let weight = t * t * (3. - 2. * t);
            below = below.max((tile.bottom - height + 4.).max(0.) * weight);
        }
        Section {
            above: above.clamp(0., self.top_room),
            below: below.clamp(0., self.bottom_room),
        }
    }

    pub fn affected_range(&self) -> (f32, f32) {
        self.tiles.iter().fold(
            (self.center - self.radius, self.center + self.radius),
            |(left, right), tile| {
                let shoulder = ((tile.right - tile.left) * 0.25).clamp(8., 32.);
                (
                    left.min(tile.left - shoulder),
                    right.max(tile.right + shoulder),
                )
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(peak: f32) -> Profile {
        Profile {
            center: 200.,
            radius: 105.,
            amount: 1.,
            peak,
            top_room: 60.,
            bottom_room: BOTTOM_ROOM as f32,
            corner_radius: 18.,
            tiles: vec![Tile {
                left: 152.,
                right: 248.,
                top: -32.,
                bottom: 76.,
            }],
        }
    }

    #[test]
    fn magnified_tile_is_enclosed_even_with_zero_extra_background() {
        let p = profile(0.);
        for x in 152..248 {
            let shape = p.section(x as f32, x as f32 + 1., 72.);
            assert!(
                shape.above >= 32.,
                "upper edge outside body at x={x}: {shape:?}"
            );
            assert!(
                shape.below >= 4.,
                "lower edge outside body at x={x}: {shape:?}"
            );
        }
    }

    #[test]
    fn neighbouring_tiles_share_one_smooth_crest() {
        let mut p = profile(0.12);
        p.tiles.extend([
            Tile {
                left: 80.,
                right: 148.,
                top: -9.,
                bottom: 72.,
            },
            Tile {
                left: 252.,
                right: 320.,
                top: -9.,
                bottom: 72.,
            },
        ]);
        let outline = p.outline(400., 72., Ends::default());
        let rise = |x| -outline.cross_at(x).unwrap().0;
        assert!(rise(200.) <= 36. && rise(200.) > rise(160.));
        for tile in &p.tiles {
            assert!(rise(tile.left) >= -tile.top && rise(tile.right) >= -tile.top);
        }
        for i in 20..200 {
            let x = i as f32;
            assert!(rise(x) <= rise(x + 1.) + 0.001);
            assert!((rise(x) - rise(400. - x)).abs() < 0.001);
            assert!((rise(x + 1.) - 2. * rise(x) + rise(x - 1.)).abs() < 0.05);
        }
    }

    #[test]
    fn neighbouring_tile_does_not_snap_the_shoulder_outward() {
        let mut p = profile(0.12);
        p.tiles.push(Tile {
            left: 260.,
            right: 365.,
            top: 1.001,
            bottom: 72.,
        });
        let before = p.crest(72.);
        p.tiles[1].top = 0.999;
        let after = p.crest(72.);
        assert!((before.at(295.) - after.at(295.)).abs() < 0.2);
    }

    #[test]
    fn configured_background_only_animates_both_edges_without_far_growth() {
        let mut p = profile(0.25);
        p.tiles.clear();
        let center = p.section(199., 201., 80.);
        assert_eq!(center.above, 20.);
        assert_eq!(center.below, BOTTOM_ROOM as f32);
        assert_eq!(
            p.section(10., 11., 80.),
            Section {
                above: 0.,
                below: 0.
            }
        );
    }

    #[test]
    fn second_icon_cannot_pinch_either_rounded_end() {
        for mirror in [false, true] {
            let mut p = profile(0.12);
            p.center = 112.;
            p.tiles = vec![
                Tile {
                    left: 6.,
                    right: 71.,
                    top: 0.,
                    bottom: 78.,
                },
                Tile {
                    left: 74.,
                    right: 164.,
                    top: -18.,
                    bottom: 80.,
                },
            ];
            if mirror {
                p.center = 480. - p.center;
                for t in &mut p.tiles {
                    (t.left, t.right) = (480. - t.right, 480. - t.left);
                }
            }
            let outline = p.outline(480., 84., Ends::default());
            let at = |d| outline.cross_at(if mirror { 480. - d } else { d }).unwrap();
            for i in 0..72 {
                let d = i as f32 / 4.;
                let (top, bottom) = at(d);
                let (next_top, next_bottom) = at(d + 0.25);
                assert!(top >= next_top && bottom <= next_bottom, "pinched at {d}");
            }
            assert!((at(18.).0 - at(18.5).0).abs() < 0.03);
            assert!((at(18.).1 - at(18.5).1).abs() < 0.03);
        }
    }

    #[test]
    fn input_cross_uses_the_same_scaled_rounded_inset_as_the_paint() {
        let p = profile(0.10);
        let inset = rounded_inset(2., 18.);
        let shape = p.section(163., 165., 72.);
        let (top, bottom) = shape.painted_cross(72., inset);
        assert!((top + shape.above - inset * shape.scale(72.)).abs() < 1e-4);
        assert!((bottom - 72. - shape.below + inset * shape.scale(72.)).abs() < 1e-4);
        assert!(top >= -p.top_room && bottom <= 72. + p.bottom_room);
        assert_eq!(rounded_inset(18., 18.), 0.);
        assert_eq!(rounded_inset(0., 18.), 18.);
    }

    #[test]
    fn only_affected_range_grows_and_motion_room_is_bounded() {
        let mut p = profile(0.);
        p.tiles[0].left = -40.;
        let (left, right) = p.affected_range();
        assert!(left < -40. && right >= p.center + p.radius);
        for x in -72..360 {
            let shape = p.section(x as f32, x as f32 + 1., 72.);
            assert!(shape.above >= 0. && shape.above <= p.top_room);
            assert!(shape.below >= 0. && shape.below <= BOTTOM_ROOM as f32);
        }
        assert_eq!(ATTENTION_ROOM, 6);
    }

    #[test]
    fn rightmost_growth_never_extends_the_distant_left_cap() {
        let end = Ends::bounded(0., 18., 28., 28.);
        assert_eq!(
            end,
            Ends {
                leading: 0.,
                trailing: 18.
            }
        );
        assert!((end.span(480.) - 1.0375).abs() < 1e-5);
        assert_eq!(end.shift(), 9.);
    }

    #[test]
    fn leading_and_trailing_caps_are_bounded_independently() {
        let end = Ends::bounded(32., 0., 12., 24.);
        assert_eq!(
            end,
            Ends {
                leading: 12.,
                trailing: 0.
            }
        );
        assert_eq!(end.shift(), -6.);
        assert_eq!(
            Ends::bounded(-5., 500., 12., 24.),
            Ends {
                leading: 0.,
                trailing: 24.
            }
        );
    }

    #[test]
    fn distant_cap_keeps_its_original_rounding_not_just_endpoint() {
        let ends = Ends::bounded(0., 24., 30., 30.);
        let outline = Profile::idle(18.).outline(480., 72., ends);
        assert_eq!(outline.points().first().unwrap().x, 0.);
        assert_eq!(outline.points().last().unwrap().x, 504.);
        assert_eq!(outline.cross_at(18.), Some((0., 72.)));
        assert_eq!(outline.cross_at(486.), Some((0., 72.)));
        assert_eq!(outline.cross_at(502.), outline.cross_at(2.));
        assert_eq!(ends.inset_distance(480., 18., 2., 2.), 2.);
        assert_eq!(ends.inset_distance(480., 18., 502., 502.), 2.);
        let degenerate = Ends::bounded(0., 8., 10., 10.);
        let pill = Profile::idle(12.).outline(24., 24., degenerate);
        assert_eq!(pill.points().last().unwrap().x, 32.);
        assert!((degenerate.inset_distance(24., 12., 4., 4.) - 3.).abs() < 1e-4);
    }

    #[test]
    fn lower_only_deformation_does_not_make_transparent_upper_corner_clickable() {
        let section = Section {
            above: 0.,
            below: 8.,
        };
        let inset = 12.;
        let (lo, hi) = section.input_cross(64., inset);
        assert_eq!((lo, hi), section.painted_cross(64., inset));
        assert!(
            lo > 13.,
            "old static union intercepted a transparent corner pixel"
        );
    }

    #[test]
    fn complete_continuous_outline_keeps_the_untouched_cap_identical() {
        let p = profile(0.);
        let width = 480.;
        let height = 72.;
        let idle = Profile::idle(18.).outline(width, height, Ends::default());
        let active = p.outline(width, height, Ends::bounded(0., 18., 28., 28.));
        assert_eq!(idle.points().first().unwrap().x, 0.);
        assert_eq!(active.points().last().unwrap().x, 498.);
        for i in 0..=72 {
            let x = i as f32 / 4.;
            let plain = idle.cross_at(x).unwrap();
            let live = active.cross_at(x).unwrap();
            assert_eq!(plain, live, "far cap changed at {x}");
            let inset = rounded_inset(x, 18.);
            assert!(
                (plain.0 - inset).abs() <= 0.1,
                "cap not rounded at {x}: {plain:?}"
            );
        }
        assert!(active.points().windows(2).all(|ab| ab[0].x < ab[1].x));
        assert!(active.cross_at(-0.1).is_none());
        assert!(active.cross_at(498.1).is_none());
    }
}
