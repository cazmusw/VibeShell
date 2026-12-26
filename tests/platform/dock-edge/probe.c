/* Integration fixture only: use a disposable headless seat; never the login display. */
#include <gtk/gtk.h>
#include <gtk4-layer-shell.h>
#include <glib-unix.h>
#include <wayland-client.h>
#include <stdio.h>
#include <string.h>
#include "edge-client.h"

static struct wl_display *aux;
static struct mosaic_dock_edge_v1 *edge;
static GtkWindow *window;
static gboolean dock;
static gboolean maximized;
static gboolean reserve;
static uint32_t generation;

static void held(void *data, struct mosaic_dock_edge_v1 *e, uint32_t g)
{ (void)data; (void)e; printf("HELD %u\n", g); }
static void finished(void *data, struct mosaic_dock_edge_v1 *e, uint32_t g)
{ (void)data; (void)e; printf("FINISHED %u\n", g); }
static const struct mosaic_dock_edge_v1_listener listener = {held, finished};

static void global(void *data, struct wl_registry *r, uint32_t n, const char *name, uint32_t v)
{
	(void)data; (void)v;
	if (!strcmp(name, "mosaic_dock_edge_v1")) {
		edge = wl_registry_bind(r, n, &mosaic_dock_edge_v1_interface, 1);
		mosaic_dock_edge_v1_add_listener(edge, &listener, NULL);
	}
}
static void removed(void *data, struct wl_registry *r, uint32_t n)
{ (void)data; (void)r; (void)n; }
static const struct wl_registry_listener reg_listener = {global, removed};
static gboolean dispatch(int fd, GIOCondition condition, gpointer data)
{
	(void)fd; (void)data;
	if ((condition & (G_IO_HUP | G_IO_ERR)) || wl_display_dispatch(aux) < 0) return G_SOURCE_REMOVE;
	return G_SOURCE_CONTINUE;
}

static void enter(GtkEventControllerMotion *m, double x, double y, gpointer data)
{
	(void)m; (void)y; (void)data;
	if (dock && x >= 80. && x < 120. && edge) {
		mosaic_dock_edge_v1_arm(edge, ++generation, 80, 120);
		/* Fence only in this test fixture so native motion cannot race arming. */
		wl_display_roundtrip(aux);
		printf("ARM %u\n", generation);
	}
}
static void pressed(GtkGestureClick *c, int n, double x, double y, gpointer data)
{ (void)c; (void)n; (void)x; (void)y; (void)data; puts(dock ? "DOCK_CLICK" : "DESKTOP_CLICK"); }

static void resized(GtkDrawingArea *area, int width, int height, gpointer data)
{
	(void)area; (void)data;
	printf("SIZE %d %d\n", width, height);
}

/* A native transparent input reserve inside the layer, independent from its
 * existing 12 px external margin. It never accepts a synthetic gap click. */
static void reserve_resized(GtkDrawingArea *area, int width, int height, gpointer data)
{
	(void)area; (void)data;
	GdkSurface *surface = gtk_native_get_surface(GTK_NATIVE(window));
	if (!surface) return;
	cairo_rectangle_int_t rect = {0, 0, width, MAX(0, height - 8)};
	cairo_region_t *region = cairo_region_create_rectangle(&rect);
	gdk_surface_set_input_region(surface, region);
	cairo_region_destroy(region);
}
static void reserve_draw(GtkDrawingArea *area, cairo_t *cr, int width, int height, gpointer data)
{
	(void)area; (void)data;
	cairo_set_source_rgb(cr, .2, .3, .4);
	cairo_rectangle(cr, 0, 0, width, MAX(0, height - 8));
	cairo_fill(cr);
}

static gboolean command(int fd, GIOCondition condition, gpointer data)
{
	(void)fd; (void)data;
	char line[32];
	if (condition & (G_IO_HUP | G_IO_ERR) || !fgets(line, sizeof(line), stdin)) return G_SOURCE_REMOVE;
	if (!strcmp(line, "unmap\n")) gtk_widget_set_visible(GTK_WIDGET(window), FALSE);
	if (!strcmp(line, "map\n")) gtk_window_present(window);
	return G_SOURCE_CONTINUE;
}

int main(int argc, char **argv)
{
	const char *rt = g_getenv("XDG_RUNTIME_DIR");
	if (argc != 2 || !rt ||
			(!g_str_has_prefix(rt, "/tmp/mosaic-edge-") &&
			 !g_str_has_prefix(rt, "/tmp/mosaic-dock-audit-")) ||
			!g_str_has_suffix(rt, "/runtime") || g_getenv("WAYLAND_SOCKET") ||
			g_strcmp0(g_getenv("WAYLAND_DISPLAY"), "wayland-0"))
		return 2;
	reserve = !strcmp(argv[1], "dock-reserve");
	dock = !strcmp(argv[1], "dock") || reserve;
	maximized = !strcmp(argv[1], "maximized");
	if (!dock && !maximized && strcmp(argv[1], "desktop")) return 2;
	setvbuf(stdout, NULL, _IOLBF, 0);
	gtk_init();
	if (dock) {
		aux = wl_display_connect(NULL);
		if (!aux) return 3;
		struct wl_registry *r = wl_display_get_registry(aux);
		wl_registry_add_listener(r, &reg_listener, NULL);
		if (wl_display_roundtrip(aux) < 0) return 3;
		puts(edge ? "SUPPORTED" : "UNSUPPORTED");
		g_unix_fd_add(wl_display_get_fd(aux), G_IO_IN | G_IO_ERR | G_IO_HUP, dispatch, NULL);
	}
	window = GTK_WINDOW(gtk_window_new());
	if (maximized) {
		gtk_window_set_title(window, "private maximized workarea fixture");
		gtk_window_set_decorated(window, FALSE);
		gtk_window_maximize(window);
		GtkWidget *area = gtk_drawing_area_new();
		g_signal_connect(area, "resize", G_CALLBACK(resized), NULL);
		gtk_window_set_child(window, area);
	} else {
		gtk_layer_init_for_window(window);
		gtk_layer_set_namespace(window, dock ? "mosaic-dock" : "test-edge-background");
		gtk_layer_set_layer(window, dock ? GTK_LAYER_SHELL_LAYER_TOP : GTK_LAYER_SHELL_LAYER_BACKGROUND);
		gtk_layer_set_anchor(window, GTK_LAYER_SHELL_EDGE_BOTTOM, TRUE);
		if (dock) {
			gtk_window_set_default_size(window, 200, 60);
			gtk_layer_set_margin(window, GTK_LAYER_SHELL_EDGE_BOTTOM, 12);
			gtk_layer_set_exclusive_zone(window, 0);
		} else {
			gtk_layer_set_anchor(window, GTK_LAYER_SHELL_EDGE_LEFT, TRUE);
			gtk_layer_set_anchor(window, GTK_LAYER_SHELL_EDGE_RIGHT, TRUE);
			gtk_layer_set_anchor(window, GTK_LAYER_SHELL_EDGE_TOP, TRUE);
			gtk_layer_set_exclusive_zone(window, -1);
		}
		if (reserve) {
			GtkWidget *area = gtk_drawing_area_new();
			g_signal_connect(area, "resize", G_CALLBACK(reserve_resized), NULL);
			gtk_drawing_area_set_draw_func(GTK_DRAWING_AREA(area), reserve_draw, NULL, NULL);
			gtk_window_set_child(window, area);
		} else {
			GtkWidget *label = gtk_label_new(dock ? "synthetic dock" : "synthetic desktop");
			gtk_window_set_child(window, label);
		}
	}
	GtkEventController *motion = gtk_event_controller_motion_new();
	g_signal_connect(motion, "enter", G_CALLBACK(enter), NULL);
	gtk_widget_add_controller(GTK_WIDGET(window), motion);
	GtkGesture *click = gtk_gesture_click_new();
	g_signal_connect(click, "pressed", G_CALLBACK(pressed), NULL);
	gtk_widget_add_controller(GTK_WIDGET(window), GTK_EVENT_CONTROLLER(click));
	g_unix_fd_add(0, G_IO_IN | G_IO_ERR | G_IO_HUP, command, NULL);
	gtk_window_present(window);
	puts("READY");
	g_main_loop_run(g_main_loop_new(NULL, FALSE));
	return 0;
}
