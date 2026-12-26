/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef LABWC_MOSAIC_DOCK_EDGE_H
#define LABWC_MOSAIC_DOCK_EDGE_H
struct wlr_surface;
void mosaic_dock_edge_init(void);
void mosaic_dock_edge_motion(struct wlr_surface *target);
void mosaic_dock_edge_clear(void);
#endif
