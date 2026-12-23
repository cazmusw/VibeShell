/* Integration-test companion. It is not part of the installed application.
 * Build: cc task_manager_language_fixture.c $(pkg-config --cflags --libs gio-2.0) -o language-test
 * The fixture owns Shell1 only on the fresh, private bus created by the GUI smoke harness.
 */
#include <gio/gio.h>
#include <string.h>
int main(int argc, char **argv) {
    if (argc != 3 || (!g_str_equal(argv[2], "ru") && !g_str_equal(argv[2], "en"))) return 2;
    const char *runtime=g_getenv("XDG_RUNTIME_DIR");
    if (!runtime || !strstr(runtime, "/tm-smoke-")) return 2;
    g_autofree char *expected=g_strdup_printf("unix:path=%s/session-bus",runtime);
    if (!g_str_equal(expected,argv[1])) return 2;
    g_autoptr(GError) err=NULL;
    g_autoptr(GDBusConnection) b=g_dbus_connection_new_for_address_sync(expected,
        G_DBUS_CONNECTION_FLAGS_AUTHENTICATION_CLIENT|G_DBUS_CONNECTION_FLAGS_MESSAGE_BUS_CONNECTION,
        NULL,NULL,&err);
    if (!b) return 1;
    g_autoptr(GVariant) result=g_dbus_connection_call_sync(b,"org.freedesktop.DBus","/org/freedesktop/DBus",
        "org.freedesktop.DBus","RequestName",g_variant_new("(su)","org.mosaic.Shell1",4u),
        G_VARIANT_TYPE("(u)"),0,1500,NULL,&err);
    guint32 owner=0;
    if (!result) return 1;
    g_variant_get(result,"(u)",&owner);
    if (owner!=1) return 1;
    g_usleep(200000);
    g_autofree char *toml=g_strdup_printf("schema_version=2\nrevision=7\npins=[]\n[general]\nlanguage=\"%s\"\n",argv[2]);
    if (!g_dbus_connection_emit_signal(b,NULL,"/org/mosaic/Shell1","org.mosaic.Shell1","ConfigChanged",
        g_variant_new("(ts)",(guint64)7,toml),&err)) return 1;
    if (!g_dbus_connection_flush_sync(b,NULL,&err)) return 1;
    g_usleep(250000);
    return 0;
}
