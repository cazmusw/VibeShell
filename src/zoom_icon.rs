use crate::settings::{DockEdge, IconFilter};
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};

mod contour;
use contour::{ATTENTION_ROOM, Ends};
pub(crate) use contour::{BOTTOM_ROOM, Profile as BottomProfile, Tile as BottomTile};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Icon,
    Backdrop,
    Slot,
    Indicator,
}

fn anchor(edge: DockEdge, width: f32, height: f32) -> (f32, f32) {
    match edge {
        DockEdge::Bottom => (width / 2., height),
        DockEdge::Left => (0., height / 2.),
        DockEdge::Right => (width, height / 2.),
    }
}
mod imp {
    use super::*;
    #[derive(Default)]
    pub struct ZoomIcon {
        pub child: RefCell<Option<gtk::Widget>>,
        pub size: Cell<i32>,
        pub visual: Cell<i32>,
        pub filter: Cell<IconFilter>,
        pub texture: std::cell::OnceCell<gdk::Texture>,
        pub scale: Cell<f64>,
        pub edge: Cell<DockEdge>,
        pub(super) mode: Cell<Mode>,
        pub offset: Cell<f32>,
        pub overhang: Cell<i32>,
        pub span: Cell<f64>,
        pub(super) bottom_ends: Cell<Ends>,
        pub lens: Cell<Option<(f32, f32, f32)>>,
        pub(super) bottom_profile: RefCell<Option<BottomProfile>>,
        pub bottom_radius: Cell<f32>,
        pub attention_lift: Cell<f32>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for ZoomIcon {
        const NAME: &'static str = "MosaicZoomIcon";
        type Type = super::ZoomIcon;
        type ParentType = gtk::Widget;
        fn class_init(class: &mut Self::Class) {
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }
    impl ObjectImpl for ZoomIcon {
        fn constructed(&self) {
            self.parent_constructed();
            self.scale.set(1.);
            self.span.set(1.);
            self.obj().set_overflow(gtk::Overflow::Visible);
        }
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }
    impl WidgetImpl for ZoomIcon {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if self.mode.get() != Mode::Icon {
                return self
                    .child
                    .borrow()
                    .as_ref()
                    .map_or((0, 0, -1, -1), |child| child.measure(orientation, for_size));
            }
            if let Some(child) = self.child.borrow().as_ref() {
                child.measure(orientation, for_size);
            }
            let size = self.size.get();
            (size, size, -1, -1)
        }
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                if self.mode.get() == Mode::Slot {
                    let offset = self.offset.get();
                    let overhang = self.overhang.get();
                    let (width, height, point) = match self.edge.get() {
                        DockEdge::Bottom => (
                            width,
                            height + overhang,
                            graphene::Point::new(offset, -overhang as f32),
                        ),
                        DockEdge::Left => {
                            (width + overhang, height, graphene::Point::new(0., offset))
                        }
                        DockEdge::Right => (
                            width + overhang,
                            height,
                            graphene::Point::new(-overhang as f32, offset),
                        ),
                    };
                    child.allocate(
                        width,
                        height,
                        baseline,
                        Some(gsk::Transform::new().translate(&point)),
                    );
                } else if matches!(self.mode.get(), Mode::Backdrop | Mode::Indicator) {
                    child.allocate(width, height, -1, None);
                } else {
                    let size = self.visual.get();
                    let placement = gsk::Transform::new().translate(&graphene::Point::new(
                        (width - size) as f32 / 2.,
                        (height - size) as f32 / 2.,
                    ));
                    child.allocate(size, size, -1, Some(placement));
                }
            }
        }
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(child) = self.child.borrow().as_ref() {
                let object = self.obj();
                if self.mode.get() == Mode::Slot {
                    object.snapshot_child(child, snapshot);
                    return;
                }
                if self.mode.get() == Mode::Indicator {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(0., self.offset.get()));
                    object.snapshot_child(child, snapshot);
                    snapshot.restore();
                    return;
                }
                let w = object.width() as f32;
                let h = object.height() as f32;
                if self.mode.get() == Mode::Backdrop {
                    if self.edge.get() == DockEdge::Bottom {
                        let idle = BottomProfile::idle(self.bottom_radius.get());
                        let profile = self.bottom_profile.borrow();
                        object.snapshot_bottom_backdrop(
                            child,
                            snapshot,
                            profile.as_ref().unwrap_or(&idle),
                        );
                        return;
                    }
                    if let Some(lens) = self.lens.get() {
                        object.snapshot_local_backdrop(child, snapshot, lens);
                        return;
                    }
                }
                let (x, y) = object.pivot(w, h);
                snapshot.save();
                let (dx, dy) = object.attention_offset();
                snapshot.translate(&graphene::Point::new(dx + object.backdrop_shift(), dy));
                snapshot.translate(&gtk::graphene::Point::new(x, y));
                let (sx, sy) = object.axes();
                snapshot.scale(sx, sy);
                snapshot.translate(&gtk::graphene::Point::new(-x, -y));
                let size = self.visual.get() as f32;
                let tile = self.mode.get() == Mode::Icon;
                if tile {
                    let bounds = graphene::Rect::new(
                        (object.width() as f32 - size) / 2.,
                        (object.height() as f32 - size) / 2.,
                        size,
                        size,
                    );
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, size * 0.23));
                    snapshot.append_color(&object.color(), &bounds);
                }
                if let Some(texture) = self.texture.get() {
                    let ratio = size / texture.width().max(texture.height()) as f32;
                    let width = texture.width() as f32 * ratio;
                    let height = texture.height() as f32 * ratio;
                    let bounds = graphene::Rect::new(
                        (object.width() as f32 - width) / 2.,
                        (object.height() as f32 - height) / 2.,
                        width,
                        height,
                    );
                    let filter = match self.filter.get() {
                        IconFilter::Linear => gsk::ScalingFilter::Linear,
                        IconFilter::Smooth => gsk::ScalingFilter::Trilinear,
                        IconFilter::Nearest => gsk::ScalingFilter::Nearest,
                    };
                    snapshot.append_scaled_texture(texture, filter, &bounds);
                } else {
                    object.snapshot_child(child, snapshot);
                }
                if tile {
                    snapshot.pop();
                }
                snapshot.restore();
            }
        }
    }
}
glib::wrapper! {pub struct ZoomIcon(ObjectSubclass<imp::ZoomIcon>) @extends gtk::Widget,@implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget;}
impl ZoomIcon {
    pub fn new(child: &gtk::Widget, size: i32) -> Self {
        let icon = Self::wrap(child);
        icon.add_css_class("dock-icon");
        if let Some(texture) = child
            .downcast_ref::<gtk::Picture>()
            .and_then(gtk::Picture::paintable)
            .and_downcast::<gdk::Texture>()
        {
            let _ = icon.imp().texture.set(texture);
        }
        icon.set_sizes(size, size);
        icon
    }
    pub fn backdrop(child: &impl IsA<gtk::Widget>) -> Self {
        let surface = Self::wrap(child.as_ref());
        surface.imp().mode.set(Mode::Backdrop);
        surface
            .imp()
            .bottom_radius
            .set(crate::settings::Dock::default().corner_radius as f32);
        surface.set_can_target(false);
        surface
    }
    pub fn slot(child: &impl IsA<gtk::Widget>) -> Self {
        let slot = Self::wrap(child.as_ref());
        slot.imp().mode.set(Mode::Slot);
        slot
    }
    pub(crate) fn indicator(child: &gtk::DrawingArea) -> Self {
        let track = Self::wrap(child.as_ref());
        track.imp().mode.set(Mode::Indicator);
        track.set_can_target(false);
        track
    }
    pub fn set_offset(&self, offset: f64) -> bool {
        let offset = offset as f32;
        let changed = (self.imp().offset.replace(offset) - offset).abs() > 0.001;
        if changed {
            if self.imp().mode.get() == Mode::Indicator {
                self.queue_draw();
            } else {
                self.queue_allocate();
            }
        }
        changed
    }
    pub fn set_overhang(&self, overhang: i32) -> bool {
        let changed = self.imp().overhang.replace(overhang) != overhang;
        if changed {
            self.queue_allocate();
        }
        changed
    }
    fn wrap(child: &gtk::Widget) -> Self {
        let widget: Self = glib::Object::builder().build();
        child.set_parent(&widget);
        *widget.imp().child.borrow_mut() = Some(child.clone());
        widget
    }
    pub(crate) fn outward_pivot(&self) -> f32 {
        (self.imp().visual.get() as f32 / 2.).min(12.)
    }
    fn pivot(&self, w: f32, h: f32) -> (f32, f32) {
        if self.imp().mode.get() == Mode::Icon {
            // Grow around the original center. For very large tiles, reserve
            // the edge track for running indicators instead of clipping icons.
            let outward = self.outward_pivot();
            return match self.imp().edge.get() {
                DockEdge::Bottom => (w / 2., h - outward),
                DockEdge::Left => (outward, h / 2.),
                DockEdge::Right => (w - outward, h / 2.),
            };
        }
        anchor(self.imp().edge.get(), w, h)
    }
    // The animation is a paint transform, never a GTK measurement change.
    fn attention_offset(&self) -> (f32, f32) {
        let lift = self.imp().attention_lift.get();
        match self.imp().edge.get() {
            DockEdge::Bottom => (0., -lift),
            DockEdge::Left => (lift, 0.),
            DockEdge::Right => (-lift, 0.),
        }
    }

    pub(crate) fn set_attention_lift(&self, lift: f32) -> bool {
        let lift = lift.clamp(0., ATTENTION_ROOM as f32);
        let changed = (self.imp().attention_lift.replace(lift) - lift).abs() > 0.001;
        if changed {
            self.queue_draw();
        }
        changed
    }

    pub(crate) fn set_bottom_radius(&self, radius: f32) {
        if self.imp().bottom_radius.replace(radius) != radius {
            self.queue_draw();
        }
    }

    fn snapshot_bottom_backdrop(
        &self,
        child: &gtk::Widget,
        snap: &gtk::Snapshot,
        profile: &BottomProfile,
    ) {
        // Record the real GTK child snapshot even though the CSS rectangle
        // is not appended. Otherwise its draw-needed flag can remain set,
        // suppressing later CSS invalidation of this parent render node.
        // The child's computed semantic colours remain the paint source.
        let style = gtk::Snapshot::new();
        self.snapshot_child(child, &style);
        let _ = style.to_node();
        let outline = profile.outline(
            self.width() as f32,
            self.height() as f32,
            self.imp().bottom_ends.get(),
        );
        let points = outline.points();
        let Some(first) = points.first() else {
            return;
        };
        let builder = gsk::PathBuilder::new();
        builder.move_to(first.x, first.top);
        for p in points.iter().skip(1) {
            builder.line_to(p.x, p.top);
        }
        for p in points.iter().rev() {
            builder.line_to(p.x, p.bottom);
        }
        builder.close();
        let path = builder.to_path();
        // The CSS variables are the sole source of fill and rim colours:
        // the allocation child exposes the rim via its inert foreground.
        // One fill and one inner stroke, never separately antialiased strips.
        snap.append_fill(&path, gsk::FillRule::Winding, &child.color());
        if let Some(allocation) = child.first_child() {
            let stroke = gsk::Stroke::new(2.);
            stroke.set_line_join(gsk::LineJoin::Round);
            snap.push_fill(&path, gsk::FillRule::Winding);
            snap.append_stroke(&path, &stroke, &allocation.color());
            snap.pop();
        }
    }

    pub(crate) fn set_bottom_backdrop(&self, profile: Option<BottomProfile>) -> bool {
        let changed = *self.imp().bottom_profile.borrow() != profile;
        if changed {
            *self.imp().bottom_profile.borrow_mut() = profile;
            self.queue_draw();
        }
        changed
    }

    // Snapshot the styled surface once, then reuse the node. Outside the
    // lens there are just two unchanged regions. The bounded strips inside
    // it preserve the theme's colours/border/opacity without scaling the
    // entire plate upwards or relaying out its children.
    fn snapshot_local_backdrop(
        &self,
        child: &gtk::Widget,
        snap: &gtk::Snapshot,
        (center, radius, peak): (f32, f32, f32),
    ) {
        let scene = gtk::Snapshot::new();
        self.snapshot_child(child, &scene);
        let Some(node) = scene.to_node() else {
            return;
        };
        let w = self.width() as f32;
        let h = self.height() as f32;
        let edge = self.imp().edge.get();
        let side = edge.vertical();
        let length = if side { h } else { w };
        let (ax, ay) = anchor(edge, w, h);
        let span = self.imp().span.get() as f32;
        let outer = (length * (span - 1.) / 2.).ceil();
        Self::backdrop_strips(length, outer, (center, radius, peak), |p, q, z| {
            let (sx, sy) = if side { (z, span) } else { (span, z) };
            let clip = if side {
                graphene::Rect::new(-w, p, 3. * w, q - p)
            } else {
                graphene::Rect::new(p, -h, q - p, 3. * h)
            };
            snap.push_clip(&clip);
            snap.save();
            snap.translate(&graphene::Point::new(ax, ay));
            snap.scale(sx, sy);
            snap.translate(&graphene::Point::new(-ax, -ay));
            snap.append_node(&node);
            snap.restore();
            snap.pop();
        });
    }
    fn backdrop_strips(
        length: f32,
        outer: f32,
        (center, radius, peak): (f32, f32, f32),
        mut visit: impl FnMut(f32, f32, f32),
    ) {
        let mut p = -outer;
        let end = length + outer;
        let left = (center - radius).floor().clamp(p, end);
        let right = (center + radius).ceil().clamp(p, end);
        while p < end {
            let q = if p < left {
                left
            } else if p >= right {
                end
            } else {
                (p + 3.).min(right)
            };
            let f = (((p + q) * 0.5 - center).abs() / radius).min(1.);
            let z = 1. + peak * (1. - f * f).powi(2);
            visit(p, q, z);
            p = q;
        }
    }
    /// Extend the Wayland input mask only over the local painted bulge.
    /// A bounding box at maximum scale would intercept other windows above
    /// distant, transparent parts of the dock. Account for rounded ends.
    pub(crate) fn add_lens_input(
        &self,
        native: &impl IsA<gtk::Widget>,
        region: &gtk::cairo::Region,
        radius: f32,
    ) -> bool {
        let Some(b) = self.compute_bounds(native) else {
            return false;
        };
        if self.imp().edge.get() == DockEdge::Bottom {
            let idle = BottomProfile::idle(self.imp().bottom_radius.get());
            let profile = self.imp().bottom_profile.borrow();
            let outline = profile.as_ref().unwrap_or(&idle).outline(
                b.width(),
                b.height(),
                self.imp().bottom_ends.get(),
            );
            if let (Some(first), Some(last)) = (outline.points().first(), outline.points().last()) {
                let left = (b.x() + first.x).ceil() as i32;
                let right = (b.x() + last.x).ceil() as i32;
                for x in left..right {
                    let local = x as f32 + 0.5 - b.x();
                    if let Some((lo, hi)) = outline.cross_at(local) {
                        let top = (b.y() + lo).ceil() as i32;
                        let bottom = (b.y() + hi).floor() as i32;
                        if bottom > top {
                            let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(
                                x,
                                top,
                                1,
                                bottom - top,
                            ));
                        }
                    }
                }
            }
            return true;
        }
        let Some(lens) = self.imp().lens.get() else {
            return false;
        };
        let edge = self.imp().edge.get();
        let side = edge.vertical();
        let (along, cross, along0, cross0) = if side {
            (b.height(), b.width(), b.y(), b.x())
        } else {
            (b.width(), b.height(), b.x(), b.y())
        };
        let span = self.imp().span.get() as f32;
        let exact_outer = along * (span - 1.) / 2.;
        let r = radius.min(along / 2.).min(cross / 2.);
        Self::backdrop_strips(along, exact_outer.ceil(), lens, |p, q, z| {
            if z <= 1.0001 {
                return;
            }
            let p = p.max(-exact_outer);
            let q = q.min(along + exact_outer);
            let distance = ((p + exact_outer).min(along + exact_outer - q) / span).clamp(0., r);
            let inset = r - (r * r - (r - distance).powi(2)).max(0.).sqrt();
            let new = (cross - inset) * z;
            let (lo, hi) = if edge == DockEdge::Left {
                (cross0 + cross / 2., cross0 + new)
            } else {
                (cross0 + cross - new, cross0 + cross / 2.)
            };
            let a = (along0 + p).ceil() as i32;
            let b = (along0 + q).ceil() as i32;
            let c = lo.ceil() as i32;
            let d = hi.floor() as i32;
            if b > a && d > c {
                let rect = if side {
                    gtk::cairo::RectangleInt::new(c, a, d - c, b - a)
                } else {
                    gtk::cairo::RectangleInt::new(a, c, b - a, d - c)
                };
                let _ = region.union_rectangle(&rect);
            }
        });
        false
    }
    /// Lens center is along the stable, unscaled backdrop in its own coordinates.
    pub fn set_local_backdrop(&self, lens: Option<(f32, f32, f32)>) -> bool {
        if self.imp().lens.replace(lens) != lens {
            self.queue_draw();
            true
        } else {
            false
        }
    }
    fn backdrop_shift(&self) -> f32 {
        if self.imp().mode.get() == Mode::Backdrop && self.imp().edge.get() == DockEdge::Bottom {
            self.imp().bottom_ends.get().shift()
        } else {
            0.
        }
    }

    fn axes(&self) -> (f32, f32) {
        let scale = self.scale() as f32;
        let span = self.imp().span.get() as f32;
        if self.imp().mode.get() == Mode::Icon {
            (scale, scale)
        } else if self.imp().edge.get().vertical() {
            (scale, span)
        } else {
            (
                self.imp().bottom_ends.get().span(self.width() as f32),
                scale,
            )
        }
    }
    pub fn set_sizes(&self, size: i32, visual: i32) {
        let allocation_changed = self.imp().size.replace(size) != size;
        if self.imp().visual.replace(visual) != visual {
            if let Some(child) = self.imp().child.borrow().as_ref() {
                if let Some(image) = child.downcast_ref::<gtk::Image>() {
                    image.set_pixel_size(visual);
                } else {
                    child.set_size_request(visual, visual);
                }
            }
            self.queue_allocate();
            self.queue_draw();
        }
        if allocation_changed {
            self.queue_resize();
        }
    }
    pub fn set_filter(&self, filter: IconFilter) {
        if self.imp().filter.replace(filter) != filter {
            self.queue_draw();
        }
    }
    pub fn scale(&self) -> f64 {
        self.imp().scale.get()
    }
    pub fn set_edge(&self, edge: DockEdge) {
        if self.imp().edge.replace(edge) != edge {
            if self.imp().mode.get() == Mode::Slot {
                self.queue_allocate();
            }
            self.queue_draw();
        }
    }
    pub fn painted_bounds(&self, target: &impl IsA<gtk::Widget>) -> Option<gtk::graphene::Rect> {
        let rect = self.compute_bounds(target)?;
        let (x, y) = self.pivot(rect.width(), rect.height());
        let (sx, sy) = self.axes();
        let visual = self.imp().visual.get() as f32;
        let (width, height) = if self.imp().mode.get() == Mode::Backdrop {
            (rect.width(), rect.height())
        } else {
            (visual, visual)
        };
        let inset_x = (rect.width() - width) / 2.;
        let inset_y = (rect.height() - height) / 2.;
        let (dx, dy) = self.attention_offset();
        Some(gtk::graphene::Rect::new(
            rect.x() + dx + self.backdrop_shift() + x * (1. - sx) + inset_x * sx,
            rect.y() + dy + y * (1. - sy) + inset_y * sy,
            width * sx,
            height * sy,
        ))
    }
    pub fn set_scale(&self, scale: f64) -> bool {
        let scale = scale.clamp(1., 2.);
        let changed = (self.imp().scale.replace(scale) - scale).abs() > 0.0001;
        if changed {
            self.queue_draw();
        }
        changed
    }

    pub(crate) fn set_bottom_extension(&self, left: f32, right: f32) -> bool {
        let ends = Ends::bounded(
            left,
            right,
            self.margin_start() as f32,
            self.margin_end() as f32,
        );
        let old = self.imp().bottom_ends.replace(ends);
        let changed = (old.leading - ends.leading).abs() > 0.001
            || (old.trailing - ends.trailing).abs() > 0.001;
        if changed {
            self.queue_draw();
        }
        changed
    }

    pub fn set_backdrop_extension(&self, extension: f64) -> bool {
        // Clear the other orientation's geometry as well when hover resets.
        if self.imp().edge.get() == DockEdge::Bottom {
            return self.set_bottom_extension(extension as f32, extension as f32);
        }
        let (length, margin) = if self.imp().edge.get().vertical() {
            (self.height(), self.margin_top().min(self.margin_bottom()))
        } else {
            (self.width(), self.margin_start().min(self.margin_end()))
        };
        let span = 1. + 2. * extension.clamp(0., f64::from(margin)) / f64::from(length.max(1));
        let side_changed = (self.imp().span.replace(span) - span).abs() > 0.0001;
        let cleared = self.set_bottom_extension(0., 0.);
        let changed = side_changed || cleared;
        if changed {
            self.queue_draw();
        }
        changed
    }
}
