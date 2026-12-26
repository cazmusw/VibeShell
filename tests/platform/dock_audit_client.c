/* Private headless-seat test: one GTK process + one real Wayland app_id per ID. */
#include <gtk/gtk.h>
#include <gdk/wayland/gdkwayland.h>
#include <stdlib.h>
#include "dock_audit_notify.h"

int main(int argc, char **argv) {
    const char *runtime = g_getenv("XDG_RUNTIME_DIR");
    const char *bus = g_getenv("DBUS_SESSION_BUS_ADDRESS");
    if ((argc != 2 && argc != 3) || !runtime || !bus || !g_str_has_prefix(runtime, "/tmp/mosaic-dock-audit-") ||
        !g_str_has_suffix(runtime, "/runtime") || g_strcmp0(g_getenv("WAYLAND_DISPLAY"), "wayland-0")) return 2;
    g_autofree char *root = g_path_get_dirname(runtime);
    g_autofree char *expect = g_strdup_printf("unix:path=%s/bus", root);
    if (!g_str_equal(expect, bus) || !g_regex_match_simple("^audit-[0-9]{2}$", argv[1], 0, 0)) return 2;
    g_set_prgname(argv[1]);
    if (!gtk_init_check()) return 3;
    GtkWindow *window = GTK_WINDOW(gtk_window_new());
    guint64 variant = 0;
    gboolean notify = argc == 3 && g_str_equal(argv[2], "notifications");
    if (argc == 3 && !notify && !g_ascii_string_to_unsigned(argv[2], 10, 1, 16, &variant, NULL)) return 2;
    g_autofree char *title = variant ? g_strdup_printf("%s/%" G_GUINT64_FORMAT, argv[1], variant) : g_strdup(argv[1]);
    gtk_window_set_title(window, title);
    if (variant) {
        /* Distinct source colours identify which real windows the filmstrip actually paints. */
        const unsigned int n = (unsigned int)variant;
        g_autofree char *css = g_strdup_printf("window { background: #%02x%02x%02x; }",
            31 + (n*47)%192, 47 + (n*83)%187, 61 + (n*131)%181);
        GtkCssProvider *provider = gtk_css_provider_new();
        gtk_css_provider_load_from_string(provider, css);
        gtk_style_context_add_provider_for_display(gtk_widget_get_display(GTK_WIDGET(window)),
            GTK_STYLE_PROVIDER(provider), GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
        g_object_unref(provider);
    }
    gtk_window_set_default_size(window, 156, 80);
    gtk_widget_realize(GTK_WIDGET(window));
    GdkSurface *surface = gtk_native_get_surface(GTK_NATIVE(window));
    if (!GDK_IS_WAYLAND_TOPLEVEL(surface)) return 4;
    gdk_wayland_toplevel_set_application_id(GDK_TOPLEVEL(surface), argv[1]);
    gtk_window_present(window);
    g_autoptr(GIOChannel) commands = NULL;
    g_autoptr(GDBusConnection) notification_bus = NULL;
    FixtureNotification fixture = { .app = argv[1], .bus = NULL };
    if (notify) {
        /* One checked private session-bus connection per synthetic sender. The
         * bus assigns a unique name for this connection, not the GTK process. */
        notification_bus = g_dbus_connection_new_for_address_sync(bus,
            G_DBUS_CONNECTION_FLAGS_AUTHENTICATION_CLIENT | G_DBUS_CONNECTION_FLAGS_MESSAGE_BUS_CONNECTION,
            NULL, NULL, NULL);
        if (!notification_bus) return 5;
        fixture.bus = notification_bus;
        commands = g_io_channel_unix_new(0);
        g_io_add_watch(commands, G_IO_IN | G_IO_HUP | G_IO_ERR, fixture_notification, &fixture);
    }
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    g_signal_connect_swapped(window, "destroy", G_CALLBACK(g_main_loop_quit), loop);
    g_main_loop_run(loop);
    g_main_loop_unref(loop);
    return 0;
}
