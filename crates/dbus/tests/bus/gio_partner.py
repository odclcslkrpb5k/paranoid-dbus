"""The other side of a file that is sent: GLib's own D-Bus. Sends what it is asked for a file with that text, and says
what is in the file that comes back."""

import os
import sys

from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
read, write = os.pipe()
os.write(write, b"from GLib")
os.close(write)
files = Gio.UnixFDList.new()
files.append(read)
answer, came = bus.call_with_unix_fd_list_sync(
    sys.argv[1], "/files", "x.Files", "Swap", GLib.Variant("(h)", (0,)), GLib.VariantType("(h)"),
    Gio.DBusCallFlags.NONE, 10000, files)
print(os.read(came.get(answer.unpack()[0]), 100).decode())
