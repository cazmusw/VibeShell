/* A different solid-colour GTK toplevel per app ID, private audit seat only. */
#include <gtk/gtk.h>
#include <gdk/wayland/gdkwayland.h>

static gboolean private_seat(void) {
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

int main(int argc, char **argv) {
    guint64 n;
    if (argc != 2 || !private_seat() ||
        !g_ascii_string_to_unsigned(argv[1], 10, 1, 12, &n, NULL)) return 2;
    g_autofree char *id = g_strdup_printf("mosaic-preview-test-%02" G_GUINT64_FORMAT, n);
    g_set_prgname(id);
    if (!gtk_init_check()) return 3;
    GtkWindow *window = GTK_WINDOW(gtk_window_new());
    gtk_window_set_title(window, id);
    gtk_window_set_default_size(window, 480, 268);
    gtk_widget_realize(GTK_WIDGET(window));
    GdkSurface *surface = gtk_native_get_surface(GTK_NATIVE(window));
    if (!GDK_IS_WAYLAND_TOPLEVEL(surface)) return 4;
    gdk_wayland_toplevel_set_application_id(GDK_TOPLEVEL(surface), id);
    GtkCssProvider *provider = gtk_css_provider_new();
    const unsigned i = (unsigned)n;
    g_autofree char *css = g_strdup_printf("window {background: rgb(%u,%u,%u);}",
        40+i*4,190-i*3,45+i*5);
    gtk_css_provider_load_from_string(provider, css);
    gtk_style_context_add_provider_for_display(gtk_widget_get_display(GTK_WIDGET(window)),
        GTK_STYLE_PROVIDER(provider), GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    g_object_unref(provider);
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    g_signal_connect_swapped(window, "destroy", G_CALLBACK(g_main_loop_quit), loop);
    gtk_window_present(window);
    g_main_loop_run(loop);
    g_main_loop_unref(loop);
    return 0;
}
