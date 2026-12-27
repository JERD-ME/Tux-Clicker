# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
"""A window that writes down every click and every key that it gets, for the tests: receiver.py <file> [x y width height]. Without a place, it is as large as it can be."""
import json
import os
import sys
import time
from pathlib import Path

from PySide6.QtCore import Qt, QTimer
from PySide6.QtWidgets import QApplication, QWidget

out, place = Path(sys.argv[1]), [int(a) for a in sys.argv[2:6]]
events = []


class Receiver(QWidget):
    def note(self, event, down):
        events.append((time.monotonic(), event.button().value, down, event.position().x(), event.position().y()))

    def mousePressEvent(self, event):
        self.note(event, 1)

    mouseDoubleClickEvent = mousePressEvent

    def mouseReleaseEvent(self, event):
        self.note(event, 0)

    def key(self, event, down):
        if not event.isAutoRepeat():
            events.append((time.monotonic(), 1000 + event.nativeScanCode() - 8, down, 0, 0))

    def keyPressEvent(self, event):
        self.key(event, 1)

    def keyReleaseEvent(self, event):
        self.key(event, 0)

    def focusNextPrevChild(self, _next):
        return False

    def enterEvent(self, event):
        print("the pointer is over the receiver", flush=True)


def save():
    part = out.with_suffix(".part")
    part.write_text(json.dumps(events))
    os.replace(part, out)


app = QApplication([])
w = Receiver(None, Qt.WindowType.FramelessWindowHint)
w.setWindowTitle("receiver")
w.setStyleSheet("background: #333")
if place:
    w.setGeometry(*place)
    w.show()
else:
    w.showMaximized()
timer = QTimer(interval=100, timeout=save)
timer.start()
app.exec()
