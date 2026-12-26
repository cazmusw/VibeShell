/* Compile with: cc -std=c11 -Iintegrations/labwc-dock-edge band.c */
#include <assert.h>
#include "edge-band.h"

int main(void)
{
	struct mosaic_edge_band b = {.left = 30, .right = 82, .width = 550,
		.height = 92, .gap = 12};
	assert(mosaic_edge_band_valid(&b));
	/* The extra painted-motion reserve is transparent at rest. The
	 * owner can retain hover there, without receiving its pointer events. */
	assert(!mosaic_edge_contains(&b, 55, 83.999));
	assert(mosaic_edge_contains(&b, 55, 84));
	assert(mosaic_edge_contains(&b, 55, 91.999));
	assert(!mosaic_edge_contains(&b, 29.99, 85));
	assert(!mosaic_edge_contains(&b, 82, 85));
	assert(mosaic_edge_contains(&b, 30, 92));
	assert(mosaic_edge_contains(&b, 81.99, 103.99));
	assert(!mosaic_edge_contains(&b, 29.99, 96));
	assert(!mosaic_edge_contains(&b, 82, 96));
	assert(!mosaic_edge_contains(&b, 55, 104));
	b.gap = 24;
	assert(mosaic_edge_contains(&b, 55, 115.99));
	b.gap = 25;
	assert(!mosaic_edge_band_valid(&b));
	b.gap = 0;
	assert(!mosaic_edge_band_valid(&b));
	b.gap = 6; b.left = 0; b.right = 160;
	assert(mosaic_edge_band_valid(&b));
	b.right = 161;
	assert(!mosaic_edge_band_valid(&b));
	b.left = -1;
	assert(!mosaic_edge_band_valid(&b));
	b.left = 490; b.right = 552;
	assert(!mosaic_edge_band_valid(&b));
	b.left = 500; b.right = 500;
	assert(!mosaic_edge_band_valid(&b));
	return 0;
}
