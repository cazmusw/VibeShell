use crate::settings::{DockEdge, IconFilter};
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Icon,
    Backdrop,
    Slot,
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
        pub lens: Cell<Option<(f32, f32, f32)>>,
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
                } else if self.mode.get() == Mode::Backdrop {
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
                let w = object.width() as f32;
                let h = object.height() as f32;
                if self.mode.get() == Mode::Backdrop
                    && let Some(lens) = self.lens.get()
                {
                    object.snapshot_local_backdrop(child, snapshot, lens);
                    return;
                }
                let (x, y) = object.pivot(w, h);
                snapshot.save();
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
        surface.set_can_target(false);
        surface
    }
    pub fn slot(child: &impl IsA<gtk::Widget>) -> Self {
        let slot = Self::wrap(child.as_ref());
        slot.imp().mode.set(Mode::Slot);
        slot
    }
    pub fn set_offset(&self, offset: f64) -> bool {
        let offset = offset as f32;
        let changed = (self.imp().offset.replace(offset) - offset).abs() > 0.001;
        if changed {
            self.queue_allocate();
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
    fn pivot(&self, w: f32, h: f32) -> (f32, f32) {
        if self.imp().mode.get() == Mode::Icon {
            // Grow around the original center. For very large tiles, reserve
            // the edge track for running indicators instead of clipping icons.
            let outward = (self.imp().visual.get() as f32 / 2.).min(12.);
            return match self.imp().edge.get() {
                DockEdge::Bottom => (w / 2., h - outward),
                DockEdge::Left => (outward, h / 2.),
                DockEdge::Right => (w - outward, h / 2.),
            };
        }
        anchor(self.imp().edge.get(), w, h)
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
    ) {
        let Some(lens) = self.imp().lens.get() else {
            return;
        };
        let Some(b) = self.compute_bounds(native) else {
            return;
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
    fn axes(&self) -> (f32, f32) {
        let scale = self.scale() as f32;
        let span = self.imp().span.get() as f32;
        if self.imp().mode.get() == Mode::Icon {
            (scale, scale)
        } else if self.imp().edge.get().vertical() {
            (scale, span)
        } else {
            (span, scale)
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
        Some(gtk::graphene::Rect::new(
            rect.x() + x * (1. - sx) + inset_x * sx,
            rect.y() + y * (1. - sy) + inset_y * sy,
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

    pub fn set_backdrop_extension(&self, extension: f64) -> bool {
        let (length, margin) = if self.imp().edge.get().vertical() {
            (self.height(), self.margin_top().min(self.margin_bottom()))
        } else {
            (self.width(), self.margin_start().min(self.margin_end()))
        };
        let span = 1. + 2. * extension.clamp(0., f64::from(margin)) / f64::from(length.max(1));
        let changed = (self.imp().span.replace(span) - span).abs() > 0.0001;
        if changed {
            self.queue_draw();
        }
        changed
    }
}
