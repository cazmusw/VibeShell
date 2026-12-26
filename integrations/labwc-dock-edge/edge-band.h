/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MOSAIC_EDGE_BAND_H
#define MOSAIC_EDGE_BAND_H
#include <stdbool.h>

/* All values use the tracked layer's local logical coordinates. A Mosaic icon
 * is at most 80 logical pixels at rest and has at most 100% extra zoom. */
/* Matches the maximum eight-pixel transparent outward motion room of the
 * bottom dock. No pointer data or additional external gap is exposed. */
#define MOSAIC_DOCK_LOWER_MOTION_ROOM 8
struct mosaic_edge_band {
	int left, right, width, height, gap;
};
static inline bool
mosaic_edge_band_valid(const struct mosaic_edge_band *b)
{
	return b->gap > 0 && b->gap <= 24 && b->height > 0 &&
		b->left >= 0 && b->right > b->left && b->right <= b->width &&
		b->right - b->left <= 160;
}
static inline bool
mosaic_edge_contains(const struct mosaic_edge_band *b, double x, double y)
{
	int bottom = b->height > MOSAIC_DOCK_LOWER_MOTION_ROOM
		? b->height - MOSAIC_DOCK_LOWER_MOTION_ROOM : b->height;
	return mosaic_edge_band_valid(b) && x >= b->left && x < b->right &&
		y >= bottom && y - b->height < b->gap;
}
#endif
