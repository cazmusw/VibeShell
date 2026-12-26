/* Test-only: observe GTK parent frame clock and native GdkPopup coordinates.
 * Build as a shared library and preload in only the private audit shell. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <gtk/gtk.h>
#include <stdio.h>
#include <stdlib.h>

typedef void (*Popup)(GtkPopover*);
typedef struct { GWeakRef popup; guint serial; gint64 last; } Watch;
static guint serial;

static gboolean private_fixture(void) {
    const char *runtime = g_getenv("XDG_RUNTIME_DIR");
    const char *bus = g_getenv("DBUS_SESSION_BUS_ADDRESS");
    if (!runtime || !bus || !g_str_has_prefix(runtime, "/tmp/mosaic-vs04-") ||
        !g_str_has_suffix(runtime, "/runtime") ||
        g_strcmp0(g_getenv("WAYLAND_DISPLAY"), "wayland-0") ||
        g_strcmp0(g_getenv("WLR_BACKENDS"), "headless")) return FALSE;
    g_autofree char *root = g_path_get_dirname(runtime);
    g_autofree char *expected = g_strdup_printf("unix:path=%s/bus", root);
    return g_str_equal(expected, bus);
}

static void free_watch(gpointer data) {
    Watch *w = data;
    g_weak_ref_clear(&w->popup);
    g_free(w);
}

static gboolean frame(GtkWidget *root, GdkFrameClock *clock, gpointer data) {
    (void)root;
    Watch *w = data;
    GtkPopover *p = g_weak_ref_get(&w->popup);
    if (!p) return G_SOURCE_REMOVE;
    if (!gtk_widget_get_mapped(GTK_WIDGET(p))) {
        g_object_unref(p);
        return G_SOURCE_REMOVE;
    }
    const gint64 now = gdk_frame_clock_get_frame_time(clock);
    if (now == w->last) {
        g_object_unref(p);
        return G_SOURCE_CONTINUE;
    }
    w->last = now;
    GdkSurface *s = gtk_native_get_surface(GTK_NATIVE(p));
    GdkRectangle r = {0};
    gtk_popover_get_pointing_to(p, &r);
    if (s && GDK_IS_POPUP(s) && gdk_surface_get_mapped(s))
        fprintf(stderr, "VS04FRAME,%u,%"G_GINT64_FORMAT",%"G_GINT64_FORMAT
            ",%d,%d,%d,%d,%d,%d,%d,%d\n", w->serial, now, g_get_monotonic_time(),
            gdk_popup_get_position_x(GDK_POPUP(s)), gdk_popup_get_position_y(GDK_POPUP(s)),
            gdk_surface_get_width(s), gdk_surface_get_height(s), r.x, r.y, r.width, r.height);
    g_object_unref(p);
    return G_SOURCE_CONTINUE;
}

void gtk_popover_popup(GtkPopover *p) {
    static Popup real;
    if (!real) {
        void *sym = dlsym(RTLD_NEXT, "gtk_popover_popup");
        if (!sym) abort();
        *(void**)(&real) = sym;
    }
    real(p);
    if (!private_fixture() || !gtk_widget_has_css_class(GTK_WIDGET(p), "dock-cards")) return;
    GtkWidget *parent = gtk_widget_get_parent(GTK_WIDGET(p));
    if (!parent) return;
    Watch *w = g_new0(Watch, 1);
    g_weak_ref_init(&w->popup, p);
    w->serial = ++serial;
    gtk_widget_add_tick_callback(parent, frame, w, free_watch);
}
