/* Only the dedicated private.py fixture may call this test client. It can
 * lock its disposable nested compositor, never the active login compositor. */
#define _GNU_SOURCE
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <wayland-client.h>
#include "lock-client.h"

static struct ext_session_lock_manager_v1 *manager;
static void global(void *p, struct wl_registry *r, uint32_t n, const char *name, uint32_t v)
{
	(void)p; (void)v;
	if (!strcmp(name, "ext_session_lock_manager_v1"))
		manager = wl_registry_bind(r, n, &ext_session_lock_manager_v1_interface, 1);
}
static void removed(void *p, struct wl_registry *r, uint32_t n) { (void)p; (void)r; (void)n; }
static void locked(void *p, struct ext_session_lock_v1 *l) { (void)p; (void)l; puts("LOCKED"); }
static void finished(void *p, struct ext_session_lock_v1 *l) { (void)p; (void)l; puts("FINISHED"); }

int main(void)
{
	/* Require the actual private socket path, owned runtime mode 0700, and a
	 * marker created by this invocation's Python harness. Never consult the
	 * inherited WAYLAND_DISPLAY internally or use arbitrary descriptor input. */
	char runtime[PATH_MAX], dir[PATH_MAX], socket[PATH_MAX], marker[PATH_MAX];
	const char *rt = getenv("XDG_RUNTIME_DIR"), *parent = getenv("MOSAIC_EDGE_TEST_ROOT");
	struct stat r;
	if (!rt || !parent || getenv("WAYLAND_SOCKET") || !realpath(rt, runtime) ||
			!realpath(parent, dir) || strncmp(dir, "/tmp/mosaic-edge-", 17) ||
			strchr(dir + 17, '/') || snprintf(socket, sizeof(socket), "%s/runtime", dir) >= (int)sizeof(socket) ||
			strcmp(runtime, socket) || stat(runtime, &r) || r.st_uid != getuid() || (r.st_mode & 0777) != 0700 ||
			snprintf(marker, sizeof(marker), "%s/private-lock-fixture", dir) >= (int)sizeof(marker) ||
			stat(marker, &r) || r.st_uid != getuid() || !S_ISREG(r.st_mode) ||
			snprintf(socket, sizeof(socket), "%s/wayland-0", runtime) >= (int)sizeof(socket) ||
			lstat(socket, &r) || !S_ISSOCK(r.st_mode)) return 2;
	setvbuf(stdout, NULL, _IOLBF, 0);
	struct wl_display *d = wl_display_connect(socket);
	if (!d) return 3;
	const struct wl_registry_listener reg = {global, removed};
	struct wl_registry *registry = wl_display_get_registry(d);
	wl_registry_add_listener(registry, &reg, NULL);
	if (wl_display_roundtrip(d) < 0 || !manager) return 4;
	struct ext_session_lock_v1 *l = ext_session_lock_manager_v1_lock(manager);
	const struct ext_session_lock_v1_listener listen = {locked, finished};
	ext_session_lock_v1_add_listener(l, &listen, NULL);
	while (wl_display_dispatch(d) >= 0) {}
	return 0;
}
