/* Private GUI test: report file URIs offered via a real GTK drag; never open or execute them. */
#include <gtk/gtk.h>
static char *report;
static gboolean receive(GtkDropTarget *target, const GValue *value, double x, double y, gpointer data) {
    (void)target; (void)x; (void)y; (void)data;
    const GdkFileList *files=g_value_get_boxed(value);
    if (!files) return FALSE;
    GString *text=g_string_new(NULL);
    for (GSList *l=gdk_file_list_get_files((GdkFileList*)files); l; l=l->next) {
        char *uri=g_file_get_uri(G_FILE(l->data)); g_string_append(text,uri);g_string_append_c(text,'\n');g_free(uri);
    }
    gboolean ok=g_file_set_contents(report,text->str,-1,NULL);g_string_free(text,TRUE);return ok;
}
static void activate(GtkApplication *app, gpointer data) {
    (void)data;
    GtkWidget *w=gtk_application_window_new(app);
    gtk_window_set_title(GTK_WINDOW(w),"Private transfer receiver");
    gtk_window_set_default_size(GTK_WINDOW(w),240,180);
    gtk_window_set_child(GTK_WINDOW(w),gtk_label_new("Drop a synthetic file here"));
    GtkDropTarget *target=gtk_drop_target_new(GDK_TYPE_FILE_LIST,GDK_ACTION_COPY);
    g_signal_connect(target,"drop",G_CALLBACK(receive),NULL);
    gtk_widget_add_controller(w,GTK_EVENT_CONTROLLER(target));gtk_window_present(GTK_WINDOW(w));
}
int main(int argc,char **argv){
    const char *runtime=g_getenv("XDG_RUNTIME_DIR");
    if(argc!=2||!runtime||g_str_has_prefix(runtime,"/run/user/")||!g_strrstr(runtime,"/mosaic-archive-smoke-"))return 2;
    report=argv[1];GtkApplication *app=gtk_application_new("org.mosaic.TransferReceiver",G_APPLICATION_DEFAULT_FLAGS);
    g_signal_connect(app,"activate",G_CALLBACK(activate),NULL);int code=g_application_run(G_APPLICATION(app),1,argv);g_object_unref(app);return code;
}
