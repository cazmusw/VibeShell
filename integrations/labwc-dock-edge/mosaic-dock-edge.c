/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <stdint.h>
#include <string.h>
#include <wlr/types/wlr_compositor.h>
#include <wlr/types/wlr_cursor.h>
#include <wlr/types/wlr_layer_shell_v1.h>
#include <wlr/types/wlr_output_layout.h>
#include <wlr/types/wlr_scene.h>
#include <wlr/types/wlr_seat.h>
#include <wlr/types/wlr_security_context_v1.h>
#include <wlr/util/log.h>
#include "edge-band.h"
#include "edge-peer.h"
#include "labwc.h"
#include "session-lock.h"
#include "input/cursor.h"
#include "mosaic-dock-edge.h"
#include "mosaic-dock-edge-v1-protocol.h"

/* There is at most one continuation on labwc's seat. We never select an
 * output or a surface by caller-supplied ID, inspect the desktop's contents,
 * create an input surface, forward a button, or modify pointer focus. */
static struct {
	struct wl_resource *control;
	struct wlr_layer_surface_v1 *layer;
	uint32_t generation;
	struct mosaic_edge_band band;
	int x, y, pidfd;
	bool held;
	struct wl_event_source *process_exit;
	struct wl_listener unmap, destroy, output_gone, layout_changed, commit;
} watch;

static void
drop_watch(bool notify)
{
	if (!watch.control) return;
	if (notify) {
		mosaic_dock_edge_v1_send_finished(watch.control, watch.generation);
	}
	wl_list_remove(&watch.unmap.link);
	wl_list_remove(&watch.destroy.link);
	wl_list_remove(&watch.output_gone.link);
	wl_list_remove(&watch.layout_changed.link);
	wl_list_remove(&watch.commit.link);
	wl_event_source_remove(watch.process_exit);
	close(watch.pidfd);
	watch.control = NULL;
	watch.layer = NULL;
}

void
mosaic_dock_edge_clear(void)
{
	drop_watch(true);
}

static void
ended(struct wl_listener *listener, void *data)
{
	(void)listener;
	(void)data;
	drop_watch(true);
}

static int
owner_exited(int fd, uint32_t mask, void *data)
{
	(void)fd;
	(void)mask;
	(void)data;
	drop_watch(true);
	return 0;
}

static bool
geometry(struct wlr_layer_surface_v1 *layer, struct mosaic_edge_band *b,
		int *x, int *y)
{
	if (!layer || !layer->surface->mapped || !layer->output ||
			!layer->output->enabled || !layer->namespace ||
			strcmp(layer->namespace, "mosaic-dock") ||
			layer->current.layer != ZWLR_LAYER_SHELL_V1_LAYER_TOP ||
			layer->current.anchor != ZWLR_LAYER_SURFACE_V1_ANCHOR_BOTTOM) {
		return false;
	}
	struct wlr_scene_tree *tree = layer->surface->data;
	if (!tree || !wlr_scene_node_coords(&tree->node, x, y)) return false;
	struct wlr_box out;
	wlr_output_layout_get_box(server.output_layout, layer->output, &out);
	b->width = layer->surface->current.width;
	b->height = layer->surface->current.height;
	b->gap = layer->current.margin.bottom;
	return mosaic_edge_band_valid(b) && out.width > 0 && out.height > 0 &&
		(int64_t)out.y + out.height - *y - b->height == b->gap;
}

static bool
still_valid(void)
{
	int x, y;
	struct mosaic_edge_band b = watch.band;
	return (!server.session_lock_manager || !server.session_lock_manager->locked) &&
		geometry(watch.layer, &b, &x, &y) && x == watch.x && y == watch.y &&
		b.width == watch.band.width && b.height == watch.band.height &&
		b.gap == watch.band.gap;
}

static void
committed(struct wl_listener *listener, void *data)
{
	(void)listener;
	(void)data;
	if (!still_valid()) drop_watch(true);
}

static struct wlr_surface *
root_surface(struct wlr_surface *s)
{
	return s ? wlr_surface_get_root_surface(s) : NULL;
}

void
mosaic_dock_edge_motion(struct wlr_surface *target)
{
	if (!watch.control) return;
	if (!still_valid() || server.input_mode != LAB_INPUT_STATE_PASSTHROUGH) {
		drop_watch(true);
		return;
	}
	double x = server.seat.cursor->x - watch.x;
	double y = server.seat.cursor->y - watch.y;
	if (wlr_output_layout_output_at(server.output_layout,
			server.seat.cursor->x, server.seat.cursor->y) == watch.layer->output) {
		if (!watch.held && root_surface(target) == watch.layer->surface &&
				x >= watch.band.left && x < watch.band.right) {
			return;  /* Still on the real dock. No update goes to the client. */
		}
		if (mosaic_edge_contains(&watch.band, x, y)) {
			if (!watch.held) {
				watch.held = true;
				mosaic_dock_edge_v1_send_held(watch.control, watch.generation);
			}
			return;
		}
	}
	drop_watch(true);
}

static bool
trusted(struct wl_client *c)
{
	uid_t uid;
	wl_client_get_credentials(c, NULL, &uid, NULL);
	return uid == geteuid() && !wlr_security_context_manager_v1_lookup_client(
		server.security_context_manager_v1, c);
}

static void
arm(struct wl_client *client, struct wl_resource *resource,
		uint32_t generation, int32_t left, int32_t right)
{
	/* A request for another generation only supersedes this client's watch. */
	if (watch.control == resource) drop_watch(true);
	if (!generation || watch.control || !trusted(client) ||
			server.input_mode != LAB_INPUT_STATE_PASSTHROUGH ||
			(server.session_lock_manager && server.session_lock_manager->locked)) {
		goto denied;
	}
	struct wlr_surface *surface =
		root_surface(server.seat.wlr_seat->pointer_state.focused_surface);
	if (!surface || root_surface(get_cursor_context().surface) != surface) goto denied;
	struct wlr_layer_surface_v1 *layer = wlr_layer_surface_v1_try_from_wlr_surface(surface);
	struct mosaic_edge_band b = {.left = left, .right = right};
	int x, y;
	if (!geometry(layer, &b, &x, &y)) goto denied;
	double cx = server.seat.cursor->x - x;
	double cy = server.seat.cursor->y - y;
	if (cx < left || cx >= right || cy < 0 || cy >= b.height) goto denied;
	struct wl_client *peer = wl_resource_get_client(surface->resource);
	if (!trusted(peer)) goto denied;
	int fd = mosaic_same_peer_process(wl_client_get_fd(client), wl_client_get_fd(peer));
	if (fd < 0) goto denied;
	struct wl_event_loop *loop = wl_display_get_event_loop(server.wl_display);
	watch.process_exit = wl_event_loop_add_fd(loop, fd, WL_EVENT_READABLE,
		owner_exited, NULL);
	if (!watch.process_exit) {
		close(fd);
		goto denied;
	}
	watch.control = resource;
	watch.layer = layer;
	watch.pidfd = fd;
	watch.generation = generation;
	watch.x = x; watch.y = y; watch.band = b; watch.held = false;
	watch.unmap.notify = watch.destroy.notify = watch.output_gone.notify =
		watch.layout_changed.notify = ended;
	watch.commit.notify = committed;
	wl_signal_add(&surface->events.unmap, &watch.unmap);
	wl_signal_add(&layer->events.destroy, &watch.destroy);
	wl_signal_add(&layer->output->events.destroy, &watch.output_gone);
	wl_signal_add(&server.output_layout->events.change, &watch.layout_changed);
	wl_signal_add(&surface->events.commit, &watch.commit);
	return;
denied:
	mosaic_dock_edge_v1_send_finished(resource, generation);
}

static void
cancel(struct wl_client *client, struct wl_resource *resource, uint32_t generation)
{
	(void)client;
	if (watch.control == resource && watch.generation == generation) drop_watch(true);
}

static void
destroy(struct wl_client *client, struct wl_resource *resource)
{
	(void)client;
	wl_resource_destroy(resource);
}

static void
destroyed(struct wl_resource *resource)
{
	if (watch.control == resource) drop_watch(false);
}

static const struct mosaic_dock_edge_v1_interface impl = {
	.arm = arm, .cancel = cancel, .destroy = destroy,
};

static void
bind_edge(struct wl_client *client, void *data, uint32_t version, uint32_t id)
{
	(void)data;
	struct wl_resource *r = wl_resource_create(client, &mosaic_dock_edge_v1_interface, version, id);
	if (!r) {
		wl_client_post_no_memory(client);
		return;
	}
	wl_resource_set_implementation(r, &impl, NULL, destroyed);
}

void
mosaic_dock_edge_init(void)
{
	/* Do not advertise a feature this kernel cannot authorize. */
	int pair[2];
	if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, pair) < 0) return;
	int check = mosaic_same_peer_process(pair[0], pair[1]);
	close(pair[0]);
	close(pair[1]);
	if (check < 0) return;
	close(check);
	if (!wl_global_create(server.wl_display, &mosaic_dock_edge_v1_interface, 1, NULL, bind_edge)) {
		wlr_log(WLR_ERROR, "cannot create Mosaic dock edge continuation");
	}
}
