/* Optional input channel for the private GTK fixture. All traffic goes to the checked
 * synthetic session bus in dock_audit_client.c, from this actual application's connection. */
#include <gio/gio.h>
#include <stdio.h>
#include <string.h>

typedef struct {
    const char *app;
    GDBusConnection *bus;
} FixtureNotification;

static gboolean fixture_notification(GIOChannel *input, GIOCondition condition, gpointer data) {
    if (condition & (G_IO_HUP | G_IO_ERR)) return G_SOURCE_REMOVE;
    g_autofree char *line = NULL;
    if (g_io_channel_read_line(input, &line, NULL, NULL, NULL) != G_IO_STATUS_NORMAL) return G_SOURCE_REMOVE;
    g_strchomp(line);
    const FixtureNotification *fixture = data;
    const char *app = fixture->app;
    const char *api = "org.freedesktop.Notifications";
    const char *path = "/org/freedesktop/Notifications";
    GDBusConnection *bus = fixture->bus;
    g_autoptr(GVariant) result = NULL;
    guint64 prior = 0;
    g_auto(GStrv) words = g_strsplit(line, " ", 2);
    gboolean close = g_str_equal(words[0], "close");
    gboolean replace = g_str_equal(words[0], "replace");
    if (bus && (replace || close) && words[1] && g_ascii_string_to_unsigned(words[1], 10, 1, G_MAXUINT32, &prior, NULL)) {
        if (close) result = g_dbus_connection_call_sync(bus, api, path, api, "CloseNotification",
            g_variant_new("(u)", (guint32)prior), G_VARIANT_TYPE("()"), G_DBUS_CALL_FLAGS_NO_AUTO_START, 2000, NULL, NULL);
    }
    if (bus && (g_str_equal(line, "notify") || (replace && prior))) {
        GVariantBuilder hints;
        g_variant_builder_init(&hints, G_VARIANT_TYPE_VARDICT);
        g_autofree char *upper = g_ascii_strup(app, -1);
        g_variant_builder_add(&hints, "{sv}", "desktop-entry", g_variant_new_string(upper));
        result = g_dbus_connection_call_sync(bus, api, path, api, "Notify",
            g_variant_new("(susss@as@a{sv}i)", app, (guint32)prior, "", "Private fixture", "",
                          g_variant_new_strv(NULL, 0), g_variant_builder_end(&hints), 0),
            G_VARIANT_TYPE("(u)"), G_DBUS_CALL_FLAGS_NO_AUTO_START, 2000, NULL, NULL);
    }
    guint32 id = 0;
    if (result && !close) g_variant_get(result, "(u)", &id);
    if (result && close) puts("closed"); else printf("%u\n", id);
    fflush(stdout);
    return G_SOURCE_CONTINUE;
}
