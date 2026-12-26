use super::*;

impl Inner {
    pub(super) fn reset_hover(&self) {
        self.hover.borrow_mut().reset();
        self.body.set_local_backdrop(None);
        self.body.set_bottom_backdrop(None);
        self.body.set_backdrop_extension(0.);
        self.divider_slot.set_offset(0.);
        self.tail_slot.set_offset(0.);
        for b in self.buttons.borrow().iter() {
            b.icon.set_scale(1.);
            b.indicator.area.set_offset(0.);
            b.button.remove_css_class("magnified");
            b.slot.set_offset(0.);
            b.slot.set_overhang(0);
        }
    }
    pub(super) fn hover_enabled(&self) -> bool {
        let config = self.config.borrow();
        !self.reduced.get()
            && !self.model.borrow().dragging()
            && config.magnification
            && (config.hover.zoom_percent > 0 || config.hover.background_percent > 0)
    }
    pub(super) fn schedule_hover(self: &Rc<Self>) {
        if self.hover_enabled() {
            self.ensure_tick();
        } else {
            self.reset_hover();
        }
    }
    fn paint_hover(
        &self,
        frame: HoverFrame,
        hover: &settings::DockHover,
        visual_percent: u32,
    ) -> bool {
        let bottom = self.config.borrow().edge == DockEdge::Bottom;
        let lens = frame.axis.filter(|_| !bottom).and_then(|axis| {
            let peak = frame.amount as f32 * hover.background_percent as f32 / 100.;
            if peak <= 0.0001 {
                return None;
            }
            let bounds = self.body.compute_bounds(&self.root)?;
            let begin = if self.config.borrow().edge.vertical() {
                bounds.y()
            } else {
                bounds.x()
            };
            let radius = self.actual_size.get() as f32 * (1. + hover.radius_percent as f32 / 100.);
            Some((axis as f32 - begin, radius, peak))
        });
        let mut changed = self.body.set_local_backdrop(lens);
        let buttons = self.buttons.borrow();
        let Some(axis) = frame.axis else {
            changed |= self.body.set_bottom_backdrop(None);
            changed |= self.body.set_backdrop_extension(0.);
            changed |= self.divider_slot.set_offset(0.);
            changed |= self.tail_slot.set_offset(0.);
            for button in buttons.iter() {
                changed |= button.icon.set_scale(1.);
                changed |= button.indicator.area.set_offset(0.);
                button.button.remove_css_class("magnified");
                changed |= button.slot.set_offset(0.);
                changed |= button.slot.set_overhang(0);
            }
            return changed;
        };
        let mut positions: Vec<_> = buttons
            .iter()
            .filter_map(|button| {
                let rect = button.slot.compute_bounds(&self.root)?;
                let center = self.along_axis(
                    f64::from(rect.x() + rect.width() / 2.),
                    f64::from(rect.y() + rect.height() / 2.),
                );
                Some((center, button))
            })
            .collect();
        let reverse = positions
            .first()
            .zip(positions.last())
            .is_some_and(|(first, last)| first.0 > last.0)
            || positions.len() == 1
                && !self.config.borrow().edge.vertical()
                && self.items.direction() == gtk::TextDirection::Rtl;
        if reverse {
            positions.reverse();
        }
        let centers: Vec<_> = positions.iter().map(|(center, _)| *center).collect();
        let axis = axis + self.edge_shift.get();
        let size = self.actual_size.get();
        let visual = dock_model::visual_icon_size(size, visual_percent);
        let mut lens = dock_model::dock_lens(
            &centers,
            axis,
            f64::from(size),
            f64::from(visual),
            frame.amount,
            hover,
        );
        // The viewport can end in the middle of the list, unlike the physical
        // padding of its first/last item. Correct only the selected app, using
        // the same painted geometry as hit testing.
        if let Some(target) = self
            .hover_id
            .borrow()
            .as_ref()
            .and_then(|id| positions.iter().position(|(_, button)| &button.id == id))
            && let Some(viewport) = self.viewport_axis()
        {
            let a = self.axis_adjustment();
            let residual = if a.upper() - a.page_size() - a.lower() > 0.5 {
                dock_model::fit_viewport_lens(
                    &centers,
                    &mut lens,
                    target,
                    f64::from(visual),
                    viewport,
                    f64::from(visual) * 2.,
                )
            } else {
                0.
            };
            if residual.abs() > 0.5
                && !self.manual_scrolling.get()
                && self.anchor.borrow().is_none()
                && self.pointer_xy.get().is_some()
                && !self.viewport.is_scroll_to_focus()
            {
                let current = a.value();
                let next = (current - residual)
                    .clamp(a.lower(), (a.upper() - a.page_size()).max(a.lower()));
                if (next - current).abs() > 0.5 {
                    // Carry the lens centre in content coordinates on an internal
                    // adjustment. Retain the identity under a stationary pointer.
                    self.edge_shift.set(self.edge_shift.get() + current - next);
                    a.set_value(next);
                    changed = true;
                }
            }
        }
        let (extension, tail_offset) =
            lens.first()
                .zip(lens.last())
                .map_or((0., 0.), |(first, last)| {
                    let leading = f64::from(visual) * (first.scale - 1.) / 2. - first.offset;
                    let trailing = f64::from(visual) * (last.scale - 1.) / 2. + last.offset;
                    let tail_offset = if reverse {
                        -(leading - 5.).max(0.)
                    } else {
                        (trailing - 5.).max(0.)
                    };
                    (leading.max(trailing) - 5., tail_offset)
                });
        changed |= self.tail_slot.set_offset(tail_offset.clamp(-28., 28.));
        if self.divider_slot.parent().is_some()
            && let Some(bounds) = self.divider_slot.compute_bounds(&self.root)
        {
            let center = self.along_axis(
                f64::from(bounds.x() + bounds.width() / 2.),
                f64::from(bounds.y() + bounds.height() / 2.),
            );
            let split = centers.partition_point(|value| *value < center);
            if split > 0 && split < lens.len() {
                let (before, after) = (lens[split - 1], lens[split]);
                let offset = (before.offset + after.offset) / 2.
                    + (before.scale - after.scale) * f64::from(visual) / 4.;
                changed |= self.divider_slot.set_offset(offset);
            }
        }
        let body_bounds = bottom
            .then(|| self.body.compute_bounds(&self.root))
            .flatten();
        let viewport = self.viewport_axis();
        let mut tiles = Vec::new();
        let mut left_extension = 0_f32;
        let mut right_extension = 0_f32;
        for ((center, button), placement) in positions.into_iter().zip(lens) {
            changed |= button.slot.set_offset(placement.offset);
            changed |= button.icon.set_scale(placement.scale);
            // The bottom icon grows partly towards the indicator track.
            // Expanding the button by the full zoom leaves an empty tab above it.
            let growth = placement.scale - 1.;
            // The zoomed icon already paints its rounded tile. A fixed-width
            // button highlight would leave a rectangular tab behind it.
            let enlarged = bottom && growth > 0.0001;
            if button.button.has_css_class("magnified") != enlarged {
                if enlarged {
                    button.button.add_css_class("magnified");
                } else {
                    button.button.remove_css_class("magnified");
                }
            }
            // Follow the painted bottom edge without changing the GTK allocation.
            let drop = if bottom {
                f64::from(button.icon.outward_pivot()) * growth
            } else {
                0.
            };
            changed |= button.indicator.area.set_offset(drop);
            let overhang = if bottom {
                let outward = f64::from(button.icon.outward_pivot());
                // The button already has a 3px padding and a 1px border.
                ((f64::from(visual) - outward) * growth - 4.).max(0.)
            } else {
                f64::from(visual) * growth
            }
            .ceil() as i32;
            changed |= button.slot.set_overhang(overhang);
            if placement.scale > 1.0001
                && let (Some(body), Some((start, end)), Some(icon), Some(slot)) = (
                    body_bounds.as_ref(),
                    viewport,
                    button.icon.painted_bounds(&self.body),
                    button.slot.compute_bounds(&self.body),
                )
            {
                // The slot itself does not move. Its child allocation is
                // queued for this frame; use the intended centre now rather
                // than lag one frame behind the new scale and translation.
                let projected = (center + placement.offset) as f32 - body.x();
                // GTK's active/hover button also grows vertically with the
                // slot overhang. Enclose its painted state as well as the
                // scaled icon; otherwise the rectangular hover tile protrudes
                // above the plate even when the icon itself is covered.
                let width = icon.width().max(slot.width());
                let left = (projected - width / 2.).max(start as f32 - body.x());
                let right = (projected + width / 2.).min(end as f32 - body.x());
                if right > left {
                    left_extension = left_extension.max(-left + 6.);
                    right_extension = right_extension.max(right - body.width() + 6.);
                    tiles.push(BottomTile {
                        left,
                        right,
                        top: icon.y().min(slot.y() - overhang as f32),
                        bottom: (icon.y() + icon.height()).max(slot.y() + slot.height()),
                    });
                }
            }
        }
        let profile = body_bounds
            .as_ref()
            .filter(|_| !tiles.is_empty() || hover.background_percent > 0 && frame.amount > 0.0001)
            .map(|body| BottomProfile {
                center: frame.axis.unwrap_or(axis) as f32 - body.x(),
                radius: size as f32 * (1. + hover.radius_percent as f32 / 100.),
                amount: frame.amount as f32,
                peak: frame.amount as f32 * hover.background_percent as f32 / 100.,
                top_room: body.y().max(0.),
                bottom_room: (self.root.height() as f32 - body.y() - body.height())
                    .clamp(0., BOTTOM_ROOM as f32),
                corner_radius: self.config.borrow().corner_radius as f32,
                tiles,
            });
        changed |= self.body.set_bottom_backdrop(profile);
        if bottom {
            // A moved utilities tail also belongs to this plate; account for
            // it only on its real side, never by stretching the distant cap.
            if tail_offset.abs() > 0.001
                && let (Some(body), Some((start, end)), Some(tail)) = (
                    body_bounds.as_ref(),
                    viewport,
                    self.tail_slot.compute_bounds(&self.root),
                )
                && self.tail_slot.parent().is_some()
            {
                let left = (tail.x() + tail_offset as f32).max(start as f32) - body.x();
                let right =
                    (tail.x() + tail.width() + tail_offset as f32).min(end as f32) - body.x();
                if right > left {
                    left_extension = left_extension.max(-left + 6.);
                    right_extension = right_extension.max(right - body.width() + 6.);
                }
            }
            changed |= self
                .body
                .set_bottom_extension(left_extension, right_extension);
        } else {
            changed |= self.body.set_backdrop_extension(extension);
        }
        changed
    }
    pub(super) fn kick(self: &Rc<Self>) {
        self.settle.set(2);
        self.ensure_tick();
    }
    fn ensure_tick(self: &Rc<Self>) {
        if self.tick.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = self.root.add_tick_callback(move |_, clock| {
            let Some(i) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            i.frames.set(i.frames.get() + 1);
            i.update_scroll_hints();
            i.restore_anchor();
            i.refresh_hit();
            let active = if i.hover_enabled() {
                let config = i.config.borrow();
                let frame =
                    i.hover
                        .borrow_mut()
                        .frame(clock.frame_time(), i.pointer.get(), &config.hover);
                let active = frame.active;
                if i.paint_hover(frame, &config.hover, config.icon_visual_percent) {
                    i.settle.set(2);
                }
                active
            } else {
                false
            };
            let (hopping, moved) = i.paint_attention();
            if moved {
                i.settle.set(2);
            }
            i.edge_update();
            let settle = i.settle.get();
            if settle > 0 {
                i.input_region();
                i.settle.set(settle - 1);
            }
            if !active && !hopping && settle == 0 {
                i.tick.borrow_mut().take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        *self.tick.borrow_mut() = Some(id);
    }
}
