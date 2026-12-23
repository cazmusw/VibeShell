"""Fake logind for a private smoke test. Never opens a real system or session bus."""
from gi.repository import Gio, GLib
import os
from pathlib import Path
import sys

root=Path(sys.argv[1]).resolve()
address="unix:path="+str(root/"session-bus")
if not (root/"session-bus").is_socket() or any(os.environ.get(key)!=address for key in ("DBUS_SYSTEM_BUS_ADDRESS","DBUS_SESSION_BUS_ADDRESS")):
    raise SystemExit("fixture requires both private bus addresses")
bus=Gio.DBusConnection.new_for_address_sync(address,Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT|Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,None,None)
target="/org/freedesktop/login1"
session=target+"/session/test"
session_iface="org.freedesktop.login1.Session"
mgr="org.freedesktop.login1.Manager"
ctl="org.mosaic.TestSessionPolicy"
flag=False
descriptions=[(target,f'<interface name="{mgr}"><method name="GetSessionByPID"><arg type="u" direction="in"/><arg type="o" direction="out"/></method><signal name="PrepareForSleep"><arg type="b"/></signal></interface>'),
(session,f'<interface name="{session_iface}"><property name="LockedHint" type="b" access="read"/><signal name="Lock"/><signal name="Unlock"/></interface>'),
("/Fixture",f'<interface name="{ctl}"><method name="Change"><arg type="s" direction="in"/><arg type="b" direction="in"/></method></interface>')]

def method(conn,sender,path,iface,name,args,inv):
    global flag
    if name=="GetSessionByPID":
        # No PID information is read or disclosed.
        inv.return_value(GLib.Variant("(o)",(session,)))
    elif name=="Change":
        mode,on=args.unpack()
        if mode=="sleep":
            bus.emit_signal(None,target,mgr,"PrepareForSleep",GLib.Variant("(b)",(on,)))
        elif mode=="lock":
            flag=on
            bus.emit_signal(None,session,"org.freedesktop.DBus.Properties","PropertiesChanged",
                GLib.Variant("(sa{sv}as)",(session_iface,{"LockedHint":GLib.Variant("b",on)},[])))
        else:
            inv.return_dbus_error("org.mosaic.Test.Invalid","unknown fixture event");return
        inv.return_value(None)
    else:
        inv.return_dbus_error("org.mosaic.Test.Invalid","unknown fixture call")

def get(conn,sender,path,iface,name):return GLib.Variant("b",flag) if name=="LockedHint" else None
for path,desc in descriptions:
    info=Gio.DBusNodeInfo.new_for_xml("<node>"+desc+"</node>").interfaces[0]
    bus.register_object(path,info,method,get,None)
reply=bus.call_sync("org.freedesktop.DBus","/org/freedesktop/DBus","org.freedesktop.DBus","RequestName",
    GLib.Variant("(su)",("org.freedesktop.login1",4)),GLib.VariantType.new("(u)"),Gio.DBusCallFlags.NONE,2000,None)
if reply.unpack()!=(1,):raise SystemExit("private name unavailable")
GLib.MainLoop().run()
