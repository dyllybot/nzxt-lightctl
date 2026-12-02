import re
import sys

try:
    import tomllib
    from PyQt6.QtCore import QProcess, QRectF, QSize, Qt, QTimer, pyqtSignal
    from PyQt6.QtGui import QActionGroup, QColor, QFont, QIcon, QPainter, QPen, QPixmap
    from PyQt6.QtWidgets import (
        QApplication, QButtonGroup, QCheckBox, QColorDialog, QComboBox, QDialog, QFrame,
        QGridLayout, QHBoxLayout, QLabel, QLineEdit, QMenu, QPushButton, QSlider, QSpinBox,
        QStackedWidget, QVBoxLayout, QWidget,
    )
except ImportError as error:
    sys.exit(f"L’interface requiert Python 3.11+ et PyQt6 (python3-pyqt6). {error}")


MODES = {
    "solid": "Couleur unie",
    "rainbow": "Arc-en-ciel",
    "per-zone": "Par zone",
    "off": "Éteint",
}
ZONE_LABELS = {
    "esc-row": "Échap · F1–F6",
    "number-row": "Chiffres · F7–F12",
    "tab-row": "Tabulation",
    "caps-row": "Verr. maj.",
    "shift-row": "Majuscule",
    "ctrl-row": "Ctrl · Espace",
    "nav-cluster": "Navigation",
    "arrows": "Flèches",
    "numpad-upper": "Pavé haut",
    "numpad-lower": "Pavé bas",
}
OFF = "#000000"
DEFAULT_COLOR = "#b482ff"
FULL_BRIGHTNESS = 100
LAST_LED = 127
MIN_EFFECT_SPEED = 5
MAX_EFFECT_SPEED = 100
DEFAULT_EFFECT_SPEED = 70

# Expected LED numbers by physical row. The diagnostic can correct these positions.
MINITKL_ISO_LEDS = (
    (*range(13), 15, 13, 14, 115),
    (*range(16, 29), 30, 46, 126),
    (*range(32, 45), 61, 62, 104),
    (*range(48, 61), 47, 99),
    (*range(64, 76), 77, 78, 105),
    (80, 81, 82, 85, 89, 90, 92, 93, 94, 110),
)

STYLE = """
QWidget { color: #f0edf8; font-size: 13px; }
QWidget#window, QDialog { background: #101016; }
QFrame#panel { background: #191922; border: 1px solid #2c2a38; border-radius: 17px; }
QFrame#board { background: #121219; border: 1px solid #262432; border-radius: 13px; }
QFrame#line { background: #302d3d; border: none; }
QLabel#title { font-size: 28px; font-weight: 700; }
QLabel#heading { font-size: 19px; font-weight: 700; }
QLabel#muted { color: #b7b2c8; }
QLabel#connection { color: #c8c0d8; background: #21202c; border-radius: 12px;
                    padding: 8px 12px; }
QPushButton, QLineEdit, QComboBox, QSpinBox {
    background: #23222e; border: 1px solid #393648; border-radius: 8px;
    min-height: 34px; padding: 0 11px;
}
QPushButton:hover { background: #302a41; border-color: #786399; }
QPushButton:checked { background: #36294b; border-color: #b895fe; color: #efe5ff; }
QPushButton:focus, QLineEdit:focus, QComboBox:focus, QSpinBox:focus { border-color: #cfb7ff; }
QPushButton:disabled { background: #21202a; border-color: #302d3a; color: #9a93aa; }
QPushButton#apply { min-height: 43px; background: #c4a4ff; border: 1px solid #c4a4ff;
                    color: #211533; font-weight: 700; }
QPushButton#apply:hover { background: #d3baff; }
QPushButton#apply:focus { border: 2px solid #fff3ff; }
QPushButton#apply:disabled { background: #2d2839; border-color: #383044; color: #a49bb4; }
QPushButton#zone { text-align: left; padding: 0 7px; }
QPushButton#swatch { padding: 0; min-height: 0; }
QPushButton#profile { min-width: 100px; }
QPushButton#profile::menu-indicator { image: none; width: 0; }
QMenu { background: #23222e; border: 1px solid #393648; padding: 4px; }
QMenu::item { padding: 6px 20px; }
QMenu::item:checked { color: #cfb7ff; }
QMenu::item:selected { background: #36294b; }
QSlider { min-height: 22px; }
QSlider::groove:horizontal { height: 5px; background: #393648; border-radius: 2px; }
QSlider::sub-page:horizontal { background: #b895fe; border-radius: 2px; }
QSlider::handle:horizontal { background: #c4a4ff; border: 1px solid #c4a4ff;
                             border-radius: 7px; width: 13px; margin: -5px 0; }
QSlider::handle:horizontal:focus { border-color: #fff3ff; }
QSlider::sub-page:horizontal:disabled, QSlider::handle:horizontal:disabled {
    background: #60576f; border-color: #60576f;
}
QCheckBox { spacing: 8px; }
QCheckBox:disabled { color: #9a93aa; }
QCheckBox::indicator:disabled { background: #21202a; border: 1px solid #393648; }
QCheckBox::indicator:checked:disabled { background: #60576f; }
QComboBox QAbstractItemView {
    background: #23222e; selection-background-color: #4a3864; border: 1px solid #393648;
}
"""


def label(text, style=""):
    widget = QLabel(text)
    widget.setTextFormat(Qt.TextFormat.PlainText)
    widget.setObjectName(style)
    return widget


def swatch_icon(color):
    pixmap = QPixmap(12, 12)
    pixmap.fill(QColor(color) if color != OFF else QColor("#444052"))
    return QIcon(pixmap)


class Keyboard(QWidget):
    zone_selected = pyqtSignal(str)
    key_selected = pyqtSignal(str)

    def __init__(self):
        super().__init__()
        self.setMinimumHeight(190)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.keys = []
        self.colors = {}
        self.selected = None
        self.selected_key = None
        self.key_assignments = {}
        self.led_hints = {}
        self.led_zones = []
        self.led_labels = None
        self.layout = "standard"
        self.hit_areas = []

    @staticmethod
    def position(rect):
        return f"{rect.x():g}/{rect.y():g}"

    def set_zones(self, zones, layout):
        self.keys = []
        self.led_hints = {}
        self.layout = layout
        if layout in ("minitkl-ansi", "minitkl-iso"):
            self.set_minitkl(layout == "minitkl-iso")
            if layout == "minitkl-iso":
                for y, indices in enumerate(MINITKL_ISO_LEDS):
                    row = sorted((rect.x(), self.position(rect)) for _, rect, _ in self.keys
                                 if rect.y() == y)
                    for (_, position), led in zip(row, indices, strict=True):
                        if led is not None:
                            self.led_hints[position] = led
            self.update()
            return

        def row(zone, x, y, captions):
            for key in captions:
                caption, width = (key, 1) if isinstance(key, str) else key
                self.keys.append((zone, QRectF(x, y, width, 1), caption))
                x += width + 0.13

        row("esc-row", 0, 0, ["Esc"])
        row("esc-row", 1.65, 0, [f"F{i}" for i in range(1, 7)])
        row("number-row", 8.67, 0, [f"F{i}" for i in range(7, 13)])
        row("number-row", 0, 1.42, list("~1234567890-=") + [("⌫", 2)])
        row("tab-row", 0, 2.55, [("Tab", 1.5)] + list("QWERTYUIOP[]") + [("\\", 1.5)])
        row("caps-row", 0, 3.68, [("Caps", 1.75)] + list("ASDFGHJKL;'") + [("Enter", 2.75)])
        row("shift-row", 0, 4.81, [("Shift", 2.25)] + list("ZXCVBNM,./") + [("Shift", 3.25)])
        row("ctrl-row", 0, 5.94, [("Ctrl", 1.25), ("◆", 1.25), ("Alt", 1.25), ("", 6.25),
                                  ("Alt", 1.25), ("◆", 1.25), ("Menu", 1.25), ("Ctrl", 1.25)])
        row("nav-cluster", 17.15, 1.42, ["Ins", "Home", "PgUp"])
        row("nav-cluster", 17.15, 2.55, ["Del", "End", "PgDn"])
        row("arrows", 18.28, 4.81, ["↑"])
        row("arrows", 17.15, 5.94, ["←", "↓", "→"])

        if "numpad-upper" in zones:
            row("numpad-upper", 20.86, 1.42, ["Num", "/", "*", "−"])
            row("numpad-upper", 20.86, 2.55, ["7", "8", "9", "+"])
            row("numpad-upper", 20.86, 3.68, ["4", "5", "6", ""])
            row("numpad-lower", 20.86, 4.81, ["1", "2", "3", "↵"])
            row("numpad-lower", 20.86, 5.94, [("0", 2.13), ".", ""])
        self.update()

    def set_minitkl(self, iso):
        def row(zone, x, y, captions):
            for key in captions:
                caption, width = (key, 1) if isinstance(key, str) else key
                self.keys.append((zone, QRectF(x, y, width - 0.10, 0.90), caption))
                x += width

        row("esc-row", 0, 0, ["Esc"] + [f"F{i}" for i in range(1, 7)])
        row("number-row", 7, 0, [f"F{i}" for i in range(7, 13)])
        row("nav-cluster", 13, 0, ["F13", "Impr.", "Arrêt", "Pause"])
        numbers = "²1234567890°+" if iso else "~1234567890-="
        row("number-row", 0, 1, list(numbers) + [("⌫", 2)])
        row("nav-cluster", 15, 1, ["Ins", "Home"])
        row("tab-row", 0, 2, [("Tab", 1.5)] + list("AZERTYUIOP^$" if iso else "QWERTYUIOP[]"))
        row("nav-cluster", 15, 2, ["Del", "End"])
        row("caps-row", 0, 3, [("Caps", 1.75)] + list("QSDFGHJKLMù" if iso else "ASDFGHJKL;'"))
        row("nav-cluster", 15, 3, ["NZXT", "PgUp"])

        if iso:
            row("caps-row", 12.75, 3, ["*"])
            self.keys.append(("caps-row", QRectF(13.75, 2, 1.15, 1.90), "Enter"))
            shift = [("Shift", 1.25), "<"]
        else:
            row("tab-row", 13.5, 2, [("\\", 1.5)])
            row("caps-row", 12.75, 3, [("Enter", 2.25)])
            shift = [("Shift", 2.25)]

        row("shift-row", 0, 4, shift + list("WXCVBN,;:!" if iso else "ZXCVBNM,./")
            + [("Shift", 2.75)])
        row("arrows", 15, 4, ["↑"])
        row("nav-cluster", 16, 4, ["PgDn"])
        row("ctrl-row", 0, 5, [("Ctrl", 1.25), ("◆", 1.25), ("Alt", 1.25), ("", 6.25),
                               ("Alt Gr" if iso else "Alt", 1.25), ("Fn", 1.25), ("Ctrl", 1.25)])
        row("arrows", 14, 5, ["←", "↓", "→"])

    def effective_zone(self, zone, position, caption):
        assignment = self.key_assignments.get(position)
        if assignment and assignment.get("zone"):
            return assignment["zone"]
        if self.layout != "minitkl-iso" or not self.led_zones:
            return zone
        led = assignment["led"] if assignment else self.led_hints.get(position)
        if led is not None:
            if not assignment and any(saved["led"] == led for saved in self.key_assignments.values()):
                return ""
            return self.led_zones[led]
        return "nav-cluster" if caption in ("F13", "NZXT") else ""

    def key_color(self, zone, position):
        if self.selected_key is not None:
            if position == self.selected_key:
                return "#c4a4ff"
            if zone and zone == self.selected:
                return "#60c7ff"
        if self.key_assignments.get(position, {}).get("off"):
            return OFF
        return self.colors.get(zone, OFF)

    def paintEvent(self, event):
        if not self.keys:
            return

        width = max(rect.right() for _, rect, _ in self.keys)
        height = max(rect.bottom() for _, rect, _ in self.keys)
        scale = min((self.width() - 38) / width, (self.height() - 42) / height)
        x = (self.width() - scale * width) / 2
        y = (self.height() - scale * height) / 2
        self.hit_areas = []

        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        font = QFont(self.font())
        font.setPixelSize(max(8, round(scale * 0.31)))
        painter.setFont(font)
        for zone, rect, caption in self.keys:
            position = self.position(rect)
            zone = self.effective_zone(zone, position, caption)
            area = QRectF(x + rect.x() * scale, y + rect.y() * scale,
                          rect.width() * scale, rect.height() * scale)
            self.hit_areas.append((area, zone))
            color = QColor(self.key_color(zone, position))
            selected = zone == self.selected or position == self.selected_key
            fill = color_for_key(color, 0.21 if selected else 0.13)
            border = color_for_key(color, 0.86 if selected else 0.39)
            if position == self.selected_key:
                border = color
            painter.setBrush(fill)
            painter.setPen(QPen(border, 1.5 if selected else 1))
            painter.drawRoundedRect(area, 4, 4)
            if color != QColor(OFF):
                painter.setPen(QPen(color_for_key(color, 0.75), 1.25))
                line = QRectF(area.x() + 4, area.bottom() - 3, area.width() - 8, 1)
                painter.drawLine(line.topLeft(), line.topRight())
            painter.setPen(QColor("#e2dcea") if color != QColor(OFF) else QColor("#b7b2c8"))
            legend = caption if self.led_labels is None else self.led_labels.get(position, "?")
            painter.drawText(area, Qt.AlignmentFlag.AlignCenter, legend)

    def mouseReleaseEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton:
            for index, (rect, zone) in enumerate(self.hit_areas):
                if rect.contains(event.position()):
                    self.key_selected.emit(self.position(self.keys[index][1]))
                    self.zone_selected.emit(zone)
                    return
        super().mouseReleaseEvent(event)


def color_for_key(color, strength):
    base = (43, 40, 56) if color == QColor(OFF) else (31, 29, 42)
    return QColor(*(round(a + (b - a) * strength) for a, b in zip(base, color.getRgb()[:3])))


def valid_color(text):
    return re.fullmatch(r"#?[0-9a-fA-F]{6}", text) is not None


def build_palette(grid, colors, set_color):
    for index, swatch in enumerate(colors):
        color = swatch["color"]
        button = QPushButton(objectName="swatch")
        button.setFixedSize(QSize(26, 23))
        button.setAccessibleName(f"Couleur {swatch['name']} {color}")
        button.setToolTip(color.upper())
        button.setStyleSheet(f"QPushButton#swatch {{ background: {color}; border-radius: 7px; }}")
        button.clicked.connect(lambda checked, color=color: set_color(color))
        grid.addWidget(button, index // 8, index % 8)


class EffectEditor(QWidget):
    changed = pyqtSignal()

    def __init__(self):
        super().__init__()
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(11)
        effect_label = label("Effet à la frappe", "muted")
        self.kind = QComboBox()
        self.kind.setAccessibleName(effect_label.text())
        self.kind.setPlaceholderText("Effet non reconnu")
        for value, name in (("none", "Aucun"), ("fade", "Fondu"), ("line", "Ligne")):
            self.kind.addItem(name, value)
        layout.addWidget(effect_label)
        layout.addWidget(self.kind)

        self.options = QWidget()
        options = QVBoxLayout(self.options)
        options.setContentsMargins(0, 0, 0, 0)
        options.setSpacing(11)
        speed_row = QHBoxLayout()
        speed_label = label("Vitesse", "muted")
        self.speed = QSlider(Qt.Orientation.Horizontal)
        self.speed.setAccessibleName(speed_label.text())
        self.speed.setRange(MIN_EFFECT_SPEED, MAX_EFFECT_SPEED)
        self.speed.setValue(DEFAULT_EFFECT_SPEED)
        self.speed_value = label("100 %")
        self.speed_value.setMinimumWidth(self.speed_value.sizeHint().width())
        self.speed_value.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        speed_row.addWidget(speed_label)
        speed_row.addWidget(self.speed, 1)
        speed_row.addWidget(self.speed_value)
        options.addLayout(speed_row)

        mode_label = label("Mode de couleur", "muted")
        self.color_mode = QComboBox()
        self.color_mode.setAccessibleName(mode_label.text())
        for value, name in (("fixed", "Fixe"), ("rainbow", "Arc-en-ciel"), ("random", "Aléatoire")):
            self.color_mode.addItem(name, value)
        options.addWidget(mode_label)
        options.addWidget(self.color_mode)

        self.fixed_color = QWidget()
        fixed_color = QVBoxLayout(self.fixed_color)
        fixed_color.setContentsMargins(0, 0, 0, 0)
        fixed_color.setSpacing(7)
        color_row = QHBoxLayout()
        self.color = QLineEdit("#FFFFFF")
        self.color.setAccessibleName("Couleur de l’effet")
        self.color.setPlaceholderText("#RRGGBB")
        self.color.setMaxLength(7)
        self.color_button = QPushButton("Choisir…")
        self.color_button.clicked.connect(self.choose_color)
        color_row.addWidget(self.color)
        color_row.addWidget(self.color_button)
        fixed_color.addLayout(color_row)
        self.palette = QGridLayout()
        self.palette.setSpacing(6)
        fixed_color.addLayout(self.palette)
        options.addWidget(self.fixed_color)
        layout.addWidget(self.options)
        layout.addStretch()

        self.kind.currentIndexChanged.connect(self.sync)
        self.speed.valueChanged.connect(self.sync)
        self.color_mode.currentIndexChanged.connect(self.sync)
        self.color.textChanged.connect(self.sync)
        self.sync()

    def load(self, effect):
        self.kind.setCurrentIndex(self.kind.findData(effect["kind"]))
        self.speed.setValue(effect.get("speed", DEFAULT_EFFECT_SPEED))
        self.color_mode.setCurrentIndex(self.color_mode.findData(effect.get("color_mode", "fixed")))
        self.set_color(effect.get("color", "#FFFFFF"))

    def choose_color(self):
        text = self.color.text()
        color = QColor("#" + text.lstrip("#")) if valid_color(text) else QColor("#FFFFFF")
        selected = QColorDialog.getColor(color, self, "Couleur de l’effet")
        if selected.isValid():
            self.set_color(selected.name())

    def set_color(self, color):
        self.color.setText(color.upper())

    def sync(self):
        self.options.setVisible(self.kind.currentData() in ("fade", "line"))
        self.fixed_color.setVisible(self.color_mode.currentData() == "fixed")
        self.speed_value.setText(f"{self.speed.value()} %")
        color = self.color.text()
        self.color_button.setIcon(swatch_icon("#" + color.lstrip("#") if valid_color(color) else OFF))
        self.changed.emit()

    def command_args(self):
        kind = self.kind.currentData()
        if kind is None:
            return None
        args = ["--kind", kind]
        if kind != "none":
            color = self.color_mode.currentData()
            if color == "fixed":
                color = self.color.text()
                if not valid_color(color):
                    return None
            args.extend(["--speed", str(self.speed.value()), "--color", color])
        return args


class LightingWindow(QWidget):
    def __init__(self, binary):
        super().__init__()
        self.setObjectName("window")
        self.setWindowTitle("NZXT Lightctl")
        self.setMinimumSize(900, 640)
        self.resize(1100, 700)

        self.binary = binary
        self.zones = {}
        self.zone_buttons = {}
        self.mode = "solid"
        self.solid = DEFAULT_COLOR
        self.zone_colors = None
        self.saved = None
        self.brightness_supported = None
        self.brightness_level = None
        self.brightness_pending = False
        self.applied_lighting = None
        self.active_profile = None
        self.effect_loaded = False
        self.profile_zone_edits = set()
        self.profile_replace_zones = False
        self.pid = None
        self.layout = "standard"
        self.mapping = {}
        self.mapping_error = None
        self.can_apply = False
        self.finished = None
        self.process = QProcess(self)
        self.process.finished.connect(self.process_finished)
        self.process.errorOccurred.connect(self.process_error)
        self.profile_reader = QProcess(self)
        self.profile_reader.finished.connect(self.profile_read_finished)
        self.profile_timer = QTimer(self)
        self.profile_timer.setInterval(1500)
        self.profile_timer.timeout.connect(self.refresh_profile)

        root = QVBoxLayout(self)
        root.setContentsMargins(26, 22, 26, 20)
        root.setSpacing(16)
        header = QHBoxLayout()
        heading = QVBoxLayout()
        heading.setSpacing(2)
        heading.addWidget(label("NZXT Lightctl", "title"))
        heading.addWidget(label("Éclairage du clavier", "muted"))
        header.addLayout(heading)
        header.addStretch()
        self.profile_button = QPushButton(objectName="profile")
        self.profile_button.setToolTip("Changer de profil du clavier")
        self.profile_menu = QMenu(self.profile_button)
        profile_group = QActionGroup(self.profile_menu)
        self.profile_actions = {}
        for number in range(1, 5):
            action = self.profile_menu.addAction(f"Profil {number}")
            action.setCheckable(True)
            action.triggered.connect(lambda checked, number=number: self.select_profile(number))
            profile_group.addAction(action)
            self.profile_actions[number] = action
        self.effect_separator = self.profile_menu.addSeparator()
        self.legacy_effect_color = self.profile_menu.addAction("Couleur de l’effet du profil…")
        self.legacy_effect_color.triggered.connect(self.choose_profile_effect_color)
        self.profile_button.setMenu(self.profile_menu)
        self.profile_button.hide()
        header.addWidget(self.profile_button)
        self.connection = label("Recherche du clavier…", "connection")
        header.addWidget(self.connection, alignment=Qt.AlignmentFlag.AlignVCenter)
        self.refresh_button = QPushButton("Actualiser")
        self.refresh_button.clicked.connect(self.refresh)
        header.addWidget(self.refresh_button)
        self.diagnostic_button = QPushButton("Diagnostic LED…")
        self.diagnostic_button.clicked.connect(self.open_diagnostic)
        header.addWidget(self.diagnostic_button)
        root.addLayout(header)

        workbench = QHBoxLayout()
        workbench.setSpacing(16)
        root.addLayout(workbench, 1)

        preview, preview_layout = self.panel()
        preview_layout.addWidget(label("Schéma des zones", "heading"))
        self.device_details = label("Détection en cours…", "muted")
        preview_layout.addWidget(self.device_details)
        board = QFrame(objectName="board")
        board_layout = QVBoxLayout(board)
        board_layout.setContentsMargins(0, 0, 0, 0)
        self.keyboard = Keyboard()
        self.keyboard.zone_selected.connect(self.select_zone)
        board_layout.addWidget(self.keyboard)
        preview_layout.addWidget(board, 1)
        preview_layout.addWidget(label("Sélectionnez une zone pour modifier sa couleur.", "muted"))
        self.legend = QGridLayout()
        self.legend.setSpacing(6)
        preview_layout.addLayout(self.legend)
        workbench.addWidget(preview, 1)

        controls, control_layout = self.panel()
        controls.setFixedWidth(310)
        controls_header = QHBoxLayout()
        self.controls_heading = label("Éclairage", "heading")
        controls_header.addWidget(self.controls_heading, 1)
        self.effect_toggle = QPushButton("Effets", checkable=True)
        self.effect_toggle.setToolTip("Ouvrir les réglages de l’effet à la frappe")
        self.effect_toggle.toggled.connect(self.toggle_effects)
        controls_header.addWidget(self.effect_toggle)
        control_layout.addLayout(controls_header)

        self.controls_stack = QStackedWidget()
        self.lighting_panel = QWidget()
        lighting_layout = QVBoxLayout(self.lighting_panel)
        lighting_layout.setContentsMargins(0, 0, 0, 0)
        lighting_layout.setSpacing(11)
        self.effect_editor = EffectEditor()
        self.effect_editor.changed.connect(self.sync_actions)
        self.controls_stack.addWidget(self.lighting_panel)
        self.controls_stack.addWidget(self.effect_editor)
        control_layout.addWidget(self.controls_stack, 1)
        modes = QGridLayout()
        modes.setSpacing(7)
        self.mode_buttons = {}
        group = QButtonGroup(self)
        for index, (mode, name) in enumerate(MODES.items()):
            button = QPushButton(name, checkable=True)
            button.clicked.connect(lambda checked, mode=mode: self.change_mode(mode))
            group.addButton(button)
            self.mode_buttons[mode] = button
            modes.addWidget(button, index // 2, index % 2)
        lighting_layout.addLayout(modes)

        brightness_row = QHBoxLayout()
        brightness_label = label("Luminosité", "muted")
        self.brightness_slider = QSlider(Qt.Orientation.Horizontal)
        self.brightness_slider.setAccessibleName(brightness_label.text())
        self.brightness_slider.setRange(0, FULL_BRIGHTNESS)
        self.brightness_slider.setValue(FULL_BRIGHTNESS)
        self.brightness_value = label(f"{FULL_BRIGHTNESS} %")
        self.brightness_value.setMinimumWidth(self.brightness_value.sizeHint().width())
        self.brightness_value.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        self.brightness_slider.valueChanged.connect(self.update_brightness)
        brightness_row.addWidget(brightness_label)
        brightness_row.addWidget(self.brightness_slider, 1)
        brightness_row.addWidget(self.brightness_value)
        lighting_layout.addLayout(brightness_row)
        self.brightness_button = QPushButton("Appliquer la luminosité")
        self.brightness_button.clicked.connect(self.apply_brightness)
        lighting_layout.addWidget(self.brightness_button)

        self.editor = QWidget()
        editor = QVBoxLayout(self.editor)
        editor.setContentsMargins(0, 0, 0, 0)
        editor.setSpacing(7)
        self.zone_picker = QComboBox()
        self.zone_picker.setAccessibleName("Zone à modifier")
        self.zone_picker.currentIndexChanged.connect(self.sync)
        editor.addWidget(self.zone_picker)
        editor.addWidget(label("Couleur", "muted"))
        color_row = QHBoxLayout()
        self.color_entry = QLineEdit()
        self.color_entry.setAccessibleName("Couleur hexadécimale")
        self.color_entry.setPlaceholderText("#RRGGBB")
        self.color_entry.setMaxLength(7)
        self.color_entry.textEdited.connect(self.edit_color)
        self.color_entry.editingFinished.connect(self.normalize_color_entry)
        color_row.addWidget(self.color_entry)
        self.color_button = QPushButton("Choisir…")
        self.color_button.clicked.connect(self.choose_color)
        color_row.addWidget(self.color_button)
        editor.addLayout(color_row)
        self.palette = QGridLayout()
        self.palette.setSpacing(6)
        editor.addLayout(self.palette)
        self.zone_off_button = QPushButton("Éteindre la zone")
        self.zone_off_button.setIcon(swatch_icon(OFF))
        self.zone_off_button.clicked.connect(lambda: self.set_color(OFF))
        editor.addWidget(self.zone_off_button)
        lighting_layout.addWidget(self.editor)

        self.mode_hint = label("", "muted")
        self.mode_hint.setWordWrap(True)
        lighting_layout.addWidget(self.mode_hint)
        lighting_layout.addStretch()

        divider = QFrame(objectName="line")
        divider.setFixedHeight(1)
        control_layout.addWidget(divider)
        self.remember = QCheckBox("Mémoriser ce réglage")
        self.remember.setToolTip("Enregistre aussi l’aperçu comme préréglage local.")
        control_layout.addWidget(self.remember)
        self.apply_button = QPushButton("Appliquer au clavier", objectName="apply")
        self.apply_button.clicked.connect(self.apply_controls)
        control_layout.addWidget(self.apply_button)
        self.restore_button = QPushButton("Charger le réglage enregistré")
        self.restore_button.clicked.connect(self.restore)
        control_layout.addWidget(self.restore_button)
        workbench.addWidget(controls)

        self.feedback = label("Recherche d’un clavier NZXT Function…", "muted")
        self.feedback.setWordWrap(True)
        self.feedback.setMinimumHeight(22)
        self.feedback.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        root.addWidget(self.feedback)
        self.sync()
        QTimer.singleShot(0, self.refresh)
        self.profile_timer.start()

    def panel(self):
        frame = QFrame(objectName="panel")
        layout = QVBoxLayout(frame)
        layout.setContentsMargins(17, 16, 17, 16)
        layout.setSpacing(11)
        return frame, layout

    def refresh(self):
        self.run(["gui", "--state"], self.receive_state)

    def show_active_profile(self, number):
        self.active_profile = number if number in self.profile_actions else None
        self.profile_button.setVisible(self.active_profile is not None)
        if self.active_profile is None:
            return
        self.profile_button.setText(f"Profil {number} ▾")
        self.profile_actions[number].setChecked(True)

    def refresh_profile(self):
        if (self.active_profile is not None and self.isActiveWindow() and self.finished is None
                and self.profile_reader.state() == QProcess.ProcessState.NotRunning):
            self.profile_reader.start(self.binary, ["gui-profile"])

    def profile_read_finished(self, exit_code, exit_status):
        output = bytes(self.profile_reader.readAllStandardOutput()).decode("ascii").strip()
        if (self.finished is None and exit_status == QProcess.ExitStatus.NormalExit
                and exit_code == 0 and output.isdigit()):
            number = int(output)
            if number in self.profile_actions and number != self.active_profile:
                self.refresh()

    def select_profile(self, number):
        # Keep the checkmark on the confirmed profile while the command runs.
        self.show_active_profile(self.active_profile)
        if number == self.active_profile:
            return

        def selected(success, stdout, stderr):
            if success:
                self.refresh()
            else:
                self.feedback.setText(stderr)

        self.run(["gui-profile", str(number)], selected)

    def choose_profile_effect_color(self):
        color = QColorDialog.getColor(QColor(self.current_color()), self, "Couleur de l’effet du profil")
        if not color.isValid():
            return

        def applied(success, stdout, stderr):
            if success:
                self.feedback.setText(f"Couleur de l’effet confirmée sur le profil {int(stdout)}.")
            else:
                self.feedback.setText(stderr)

        self.feedback.setText("Écriture de la couleur du profil actif…")
        self.run(["profile-effect-color", color.name()], applied)

    def toggle_effects(self, enabled):
        self.controls_heading.setText("Effets" if enabled else "Éclairage")
        self.effect_toggle.setText("Éclairage" if enabled else "Effets")
        self.effect_toggle.setToolTip(
            "Revenir aux couleurs de fond" if enabled else "Ouvrir les réglages de l’effet à la frappe"
        )
        self.controls_stack.setCurrentWidget(self.effect_editor if enabled else self.lighting_panel)
        if enabled:
            self.refresh_effect()
        self.sync_actions()

    def refresh_effect(self):
        self.effect_loaded = False
        if self.active_profile is not None and self.can_apply:
            self.run(["gui-effect", "--profile", str(self.active_profile)], self.receive_effect)

    def receive_effect(self, success, stdout, stderr):
        if not success:
            self.feedback.setText(stderr)
            return False
        try:
            effect = tomllib.loads(stdout)
        except ValueError as error:
            self.feedback.setText(str(error))
            return False
        self.effect_editor.load(effect)
        self.effect_loaded = True
        return True

    def apply_controls(self):
        if not self.effect_toggle.isChecked():
            self.apply_lighting()
            return
        profile = self.active_profile
        args = self.effect_editor.command_args()
        if not self.effect_loaded or profile is None or args is None:
            return

        def applied(success, stdout, stderr):
            if self.receive_effect(success, stdout, stderr):
                self.feedback.setText(f"Effet enregistré dans le profil {profile}.")

        self.feedback.setText(f"Enregistrement de l’effet dans le profil {profile}…")
        self.run(["gui-effect", "--profile", str(profile), *args], applied)

    def closeEvent(self, event):
        if self.finished is not None:
            event.ignore()
        else:
            self.profile_timer.stop()
            if self.profile_reader.state() != QProcess.ProcessState.NotRunning:
                self.profile_reader.kill()
                self.profile_reader.waitForFinished(200)
            super().closeEvent(event)

    def run(self, args, finished):
        if self.finished is not None:
            return
        self.finished = finished
        self.sync_actions()
        self.process.start(self.binary, args)

    def process_finished(self, exit_code, exit_status):
        stdout = bytes(self.process.readAllStandardOutput()).decode("utf-8", errors="replace")
        stderr = bytes(self.process.readAllStandardError()).decode("utf-8", errors="replace").strip()
        self.complete(exit_status == QProcess.ExitStatus.NormalExit and exit_code == 0,
                      stdout, stderr or "La commande a échoué.")

    def process_error(self, error):
        if error == QProcess.ProcessError.FailedToStart:
            self.complete(False, "", self.process.errorString())

    def complete(self, success, stdout, stderr):
        finished, self.finished = self.finished, None
        if finished is not None:
            finished(success, stdout, stderr)
        self.sync_actions()

    def receive_state(self, success, stdout, stderr):
        if success:
            try:
                state = tomllib.loads(stdout)
            except ValueError as error:
                success, stderr = False, str(error)
        if not success:
            self.can_apply = False
            self.show_active_profile(None)
            self.connection.setText("Détection indisponible")
            self.feedback.setText(stderr)
            return

        first_load = not self.zones
        previous_pid = self.pid
        device = state.get("device")
        device_error = state.get("device_error")
        self.can_apply = device is not None and device_error is None
        self.connection.setText(
            "●  Clavier connecté" if self.can_apply
            else "○  Accès au clavier indisponible" if device_error
            else "○  Clavier non détecté"
        )
        self.connection.setToolTip(device_error or "")
        self.zones = {zone["name"]: zone["color"] for zone in state["zones"]}
        self.device_details.setText(f"{device or 'Aperçu hors connexion'}  ·  {len(self.zones)} zones")
        self.pid = state.get("pid")
        self.legacy_effect_color.setVisible(self.pid == 0x2105)
        self.effect_separator.setVisible(self.pid == 0x2105)
        if self.pid != 0x2108:
            self.effect_toggle.setChecked(False)
        profile = state.get("active_profile")
        previous_profile = self.active_profile
        self.show_active_profile(profile)
        profile_changed = (self.active_profile is not None and previous_profile is not None
                           and self.active_profile != previous_profile)
        self.brightness_supported = state.get("brightness_supported")
        self.brightness_slider.setEnabled(self.brightness_supported is not False)
        self.brightness_slider.setToolTip("Disponible sur le NZXT Function MiniTKL."
                                          if self.brightness_supported is False else "")
        self.layout = state["layout"]
        self.mapping = state["mapping"]["keys"]
        self.mapping_error = state.get("mapping_error")
        self.keyboard.led_zones = state["led_zones"]
        self.keyboard.set_zones(self.zones, self.layout)
        self.rebuild_zones(self.layout)
        if first_load:
            build_palette(self.palette, state["palette"], self.set_color)
            build_palette(self.effect_editor.palette, state["palette"], self.effect_editor.set_color)
        saved = state.get("saved")
        self.saved = (saved["mode"], dict(zip(self.zones, saved["colors"])),
                      saved.get("brightness")) if saved else None
        if first_load and self.saved:
            self.load_saved()
        if profile_changed or ("device_brightness" in state and not self.brightness_pending):
            self.brightness_pending = False
            brightness = state.get("device_brightness")
            self.show_brightness(brightness)
            if brightness is None:
                self.brightness_value.setText("—")
        if first_load or self.pid != previous_pid:
            self.applied_lighting = (self.mode, self.colors())
        if self.active_profile != previous_profile or self.pid != previous_pid:
            self.profile_zone_edits.clear()
            self.profile_replace_zones = False
        self.sync()
        self.feedback.setText(
            device_error
            or self.mapping_error
            or (f"Réglage enregistré illisible. {state['config_error']}" if "config_error" in state
                else f"Profil {self.active_profile} activé." if profile_changed
                else "Branchez un clavier NZXT Function puis cliquez sur Actualiser." if not device
                else "Réglage enregistré disponible." if self.saved else "Aucun réglage enregistré.")
        )
        if self.effect_toggle.isChecked():
            self.refresh_effect()

    def rebuild_zones(self, layout):
        selected = self.zone_picker.currentData()
        self.zone_picker.blockSignals(True)
        self.zone_picker.clear()
        for button in self.zone_buttons.values():
            self.legend.removeWidget(button)
            button.deleteLater()
        self.zone_buttons.clear()
        minitkl = layout in ("minitkl-ansi", "minitkl-iso")
        for index, zone in enumerate(self.zones):
            name = ZONE_LABELS.get(zone, zone)
            if layout == "minitkl-iso" and index < 6:
                name = f"Zone {index + 1}"
            picker_name = f"{name} · F13 · NZXT" if minitkl and zone == "nav-cluster" else name
            self.zone_picker.addItem(picker_name, zone)
            button = QPushButton(name, checkable=True, objectName="zone")
            if picker_name != name:
                button.setToolTip(picker_name)
                button.setAccessibleName(picker_name)
            button.clicked.connect(lambda checked, zone=zone: self.select_zone(zone))
            self.legend.addWidget(button, index // 4, index % 4)
            self.zone_buttons[zone] = button
        self.zone_picker.setCurrentIndex(max(0, self.zone_picker.findData(selected)))
        self.zone_picker.blockSignals(False)

    def colors(self):
        if self.mode == "rainbow":
            return self.zones
        if self.mode == "per-zone":
            return {zone: self.zone_colors.get(zone, self.solid) for zone in self.zones}
        return dict.fromkeys(self.zones, self.solid if self.mode == "solid" else OFF)

    def change_mode(self, mode):
        if mode == "per-zone" and self.mode != "per-zone":
            self.zone_colors = self.colors().copy()
            self.profile_zone_edits.clear()
            self.profile_replace_zones = False
        self.mode = mode
        self.sync()

    def select_zone(self, zone):
        index = self.zone_picker.findData(zone)
        if index != -1:
            self.zone_picker.setCurrentIndex(index)
            self.change_mode("per-zone")
        elif self.can_apply:
            self.feedback.setText("Identifiez cette touche dans Diagnostic LED.")

    def current_color(self):
        if self.mode == "per-zone" and self.zone_colors is not None:
            return self.zone_colors.get(self.zone_picker.currentData(), self.solid)
        return self.solid

    def set_color(self, color):
        self.color_entry.setText(color.upper())
        self.edit_color(color)

    def choose_color(self):
        color = QColorDialog.getColor(QColor(self.current_color()), self, "Choisir une couleur")
        if color.isValid():
            self.set_color(color.name())

    def edit_color(self, text):
        if valid_color(text):
            color = "#" + text.lstrip("#").lower()
            if self.mode == "per-zone":
                zone = self.zone_picker.currentData()
                self.zone_colors[zone] = color
                self.profile_zone_edits.add(zone)
            else:
                self.solid = color
        self.sync_preview()
        self.sync_actions()

    def normalize_color_entry(self):
        if valid_color(self.color_entry.text()):
            self.color_entry.setText(self.current_color().upper())

    def update_brightness(self, level):
        self.brightness_level = level
        self.brightness_pending = True
        self.brightness_value.setText(f"{level} %")
        self.sync_preview()
        self.sync_actions()

    def sync(self):
        self.mode_buttons[self.mode].setChecked(True)
        editable = self.mode in ("solid", "per-zone")
        self.editor.setVisible(editable)
        self.zone_picker.setVisible(self.mode == "per-zone")
        self.zone_off_button.setVisible(self.mode == "per-zone")
        self.color_entry.setText(self.current_color().upper())
        self.sync_preview()
        self.sync_actions()

    def sync_preview(self):
        colors = self.colors()
        selected = self.zone_picker.currentData() if self.mode == "per-zone" else None
        level = self.brightness_slider.value()
        if self.brightness_supported is False or level == FULL_BRIGHTNESS:
            self.keyboard.colors = colors
        else:
            scale = level / FULL_BRIGHTNESS
            self.keyboard.colors = {
                zone: QColor.fromRgb(*(round(channel * scale)
                                       for channel in QColor(color).getRgb()[:3])).name()
                for zone, color in colors.items()
            }
        self.keyboard.key_assignments = self.mapping
        self.keyboard.selected = selected
        self.keyboard.update()
        for zone, button in self.zone_buttons.items():
            button.setIcon(swatch_icon(colors[zone]))
            button.setChecked(zone == selected)
        self.color_button.setIcon(swatch_icon(self.current_color()))

    def sync_actions(self):
        idle = self.finished is None
        editing = self.mode in ("solid", "per-zone")
        invalid = editing and not valid_color(self.color_entry.text())
        hint = "Saisissez une couleur hexadécimale à six chiffres." if invalid else {
            "rainbow": "Le dégradé suit l’ordre des zones du clavier.",
            "off": "Toutes les zones seront éteintes après application.",
        }.get(self.mode, "")
        self.mode_hint.setText(hint)
        self.mode_hint.setVisible(bool(hint))
        self.refresh_button.setEnabled(idle)
        self.profile_button.setEnabled(idle and self.can_apply)
        self.diagnostic_button.setEnabled(idle and self.can_apply)
        effects = self.effect_toggle.isChecked()
        self.effect_toggle.setVisible(self.pid == 0x2108)
        effect_available = self.can_apply and self.active_profile is not None
        self.effect_toggle.setEnabled(idle and (effects or effect_available))
        effect_ready = idle and effect_available and self.effect_loaded
        self.effect_editor.setEnabled(effect_ready)
        self.remember.setEnabled(not effects)
        self.restore_button.setEnabled(idle and self.saved is not None and not effects)
        self.brightness_button.setVisible(self.brightness_supported is True)
        self.brightness_button.setEnabled(idle and self.can_apply and self.brightness_pending)
        can_apply = idle and self.can_apply and not invalid and not self.mapping_error
        if self.pid == 0x2108:
            can_apply = can_apply and self.active_profile is not None and (
                self.mode != "per-zone" or self.has_profile_zone_edits() or self.brightness_pending
            )
        if effects:
            can_apply = effect_ready and self.effect_editor.command_args() is not None
        self.apply_button.setEnabled(can_apply)
        setting = "l’effet" if effects else "l’éclairage"
        self.apply_button.setToolTip(
            f"Enregistre {setting} dans le profil {self.active_profile}."
            if self.pid == 0x2108 and self.active_profile is not None else ""
        )

    def load_saved(self):
        self.mode, colors, brightness = self.saved
        self.zone_colors = colors.copy() if self.mode == "per-zone" else None
        self.solid = next(iter(colors.values())) if self.mode == "solid" else DEFAULT_COLOR
        self.show_brightness(brightness)
        self.sync()

    def show_brightness(self, brightness):
        self.brightness_level = brightness
        level = FULL_BRIGHTNESS if brightness is None else brightness
        self.brightness_slider.blockSignals(True)
        self.brightness_slider.setValue(level)
        self.brightness_slider.blockSignals(False)
        self.brightness_value.setText(f"{level} %")

    def restore(self):
        self.load_saved()
        self.profile_zone_edits.clear()
        self.profile_replace_zones = self.mode == "per-zone"
        self.brightness_pending = self.brightness_level is not None
        self.sync_actions()
        self.feedback.setText("Réglage enregistré chargé dans l’aperçu.")

    def apply_lighting(self):
        remember = self.remember.isChecked()
        if self.pid == 0x2108:
            if self.mode == "per-zone" and not self.has_profile_zone_edits():
                self.apply_brightness()
            else:
                self.send_lighting(remember, self.brightness_pending, self.active_profile)
        elif (self.brightness_pending and self.brightness_supported and not remember
                and (self.mode, self.colors()) == self.applied_lighting):
            self.apply_brightness()
        else:
            self.send_lighting(remember, self.brightness_pending)

    def has_profile_zone_edits(self):
        return bool(self.profile_zone_edits or self.profile_replace_zones)

    def apply_brightness(self):
        level = self.brightness_level

        def applied(success, stdout, stderr):
            if success:
                if self.brightness_level == level:
                    self.brightness_pending = False
                self.feedback.setText(f"Luminosité du clavier confirmée à {level} %.")
            else:
                self.feedback.setText(stderr)

        self.feedback.setText("Réglage de la luminosité…")
        self.run(["brightness", str(level)], applied)

    def send_lighting(self, remember, apply_brightness=False, profile=None):
        colors = self.colors()
        mode = self.mode
        brightness = self.brightness_level if self.brightness_supported else None
        send_brightness = apply_brightness and brightness is not None
        profile_zones = {}
        match mode:
            case "solid":
                args = ["set", "--color", self.solid]
            case "rainbow":
                args = ["set", "--rainbow"]
            case "per-zone":
                args = ["set"]
                for zone, color in colors.items():
                    args.extend(["--zone", zone, color])
                if profile is not None:
                    profile_zones = colors.copy() if self.profile_replace_zones else {
                        zone: color for zone, color in colors.items()
                        if zone in self.profile_zone_edits
                    }
                    if not self.profile_replace_zones:
                        for zone in profile_zones:
                            args.extend(["--profile-zone", zone])
            case "off":
                args = ["off"]
        if profile is not None:
            args.extend(["--profile", str(profile)])
        if send_brightness:
            args.extend(["--brightness", str(brightness)])
        elif remember and brightness is not None:
            args.extend(["--save-brightness", str(brightness)])
        if remember:
            args.append("--save")

        def applied(success, stdout, stderr):
            if not success:
                self.feedback.setText(stderr)
                return
            self.applied_lighting = (mode, colors.copy())
            if send_brightness and self.brightness_level == brightness:
                self.brightness_pending = False
            if remember:
                self.saved = (mode, colors.copy(), brightness)
            if profile is not None:
                if self.mode == "per-zone" and profile_zones:
                    for zone, color in profile_zones.items():
                        if self.zone_colors.get(zone) == color:
                            self.profile_zone_edits.discard(zone)
                    if self.zone_colors == colors:
                        self.profile_replace_zones = False
                self.feedback.setText(f"Éclairage enregistré dans le profil {profile}.")
            else:
                self.feedback.setText("Réglage appliqué et enregistré." if remember
                                      else "Réglage appliqué au clavier.")

        self.feedback.setText(f"Enregistrement dans le profil {profile}…" if profile is not None
                              else "Application au clavier…")
        self.run(args, applied)

    def open_diagnostic(self):
        dialog = LedDiagnostic(self)
        dialog.exec()
        if dialog.restore_on_close:
            self.send_lighting(False)
        dialog.deleteLater()


class LedDiagnostic(QDialog):
    def __init__(self, window):
        super().__init__(window)
        self.window = window
        self.bindings = window.mapping
        self.restore_on_close = False
        self.color = "#ff0000"
        self.setWindowTitle("Diagnostic LED et mappage")
        self.resize(1050, 545)

        root = QVBoxLayout(self)
        root.setContentsMargins(21, 19, 21, 18)
        root.setSpacing(12)
        header = QHBoxLayout()
        header.addWidget(label("Diagnostic LED et mappage", "heading"), 1)
        self.led_ids_checkbox = QCheckBox("Afficher les numéros LED")
        self.led_ids_checkbox.setToolTip("Le signe ? indique une touche encore à identifier.")
        self.led_ids_checkbox.toggled.connect(self.update_key_labels)
        header.addWidget(self.led_ids_checkbox)
        root.addLayout(header)
        instructions = label(
            "Choisissez une touche, puis testez un numéro de LED. Quand la bonne touche "
            "s’allume, choisissez sa zone et enregistrez l’affectation.", "muted"
        )
        instructions.setWordWrap(True)
        root.addWidget(instructions)
        columns = QHBoxLayout()
        columns.setSpacing(14)
        root.addLayout(columns, 1)

        board = QFrame(objectName="board")
        board_layout = QVBoxLayout(board)
        board_layout.setContentsMargins(0, 0, 0, 0)
        self.keyboard = Keyboard()
        self.keyboard.led_zones = window.keyboard.led_zones
        self.keyboard.key_assignments = self.bindings
        self.keyboard.set_zones(window.zones, window.layout)
        self.keyboard.key_selected.connect(self.select_key)
        board_layout.addWidget(self.keyboard)
        columns.addWidget(board, 1)

        panel, controls = window.panel()
        panel.setFixedWidth(310)
        columns.addWidget(panel)
        controls.addWidget(label("Touche à identifier"))
        self.key = QComboBox()
        self.key.setAccessibleName("Touche à identifier")
        labels = [caption for _, _, caption in self.keyboard.keys]
        self.keys = {}
        for zone, rect, caption in sorted(self.keyboard.keys, key=lambda key: (key[1].y(), key[1].x())):
            position = self.keyboard.position(rect)
            name = caption or ("Espace" if rect.width() > 5 else "Touche")
            if labels.count(caption) > 1:
                name = f"{name} · rangée {rect.y():.0f}, position {rect.x():g}"
            self.key.addItem(name, position)
            self.keys[position] = (zone, caption)
        controls.addWidget(self.key)

        controls.addWidget(label("Numéro de LED"))
        test_options = QHBoxLayout()
        self.led = QSpinBox()
        self.led.setAccessibleName("Numéro de LED à tester")
        self.led.setRange(0, LAST_LED)
        test_options.addWidget(self.led, 1)
        self.color_button = QPushButton("Couleur…")
        self.color_button.setIcon(swatch_icon(self.color))
        self.color_button.clicked.connect(self.choose_color)
        test_options.addWidget(self.color_button)
        controls.addLayout(test_options)

        self.test_button = QPushButton("Tester la LED", objectName="apply")
        self.test_button.clicked.connect(lambda: self.test_led())
        controls.addWidget(self.test_button)
        steps = QHBoxLayout()
        self.previous_button = QPushButton("Tester −1")
        self.previous_button.clicked.connect(lambda: self.test_led(-1))
        steps.addWidget(self.previous_button)
        self.next_button = QPushButton("Tester +1")
        self.next_button.clicked.connect(lambda: self.test_led(1))
        steps.addWidget(self.next_button)
        controls.addLayout(steps)

        controls.addWidget(label("Zone de destination"))
        self.zone = QComboBox()
        self.zone.setAccessibleName("Zone de destination")
        self.zone.setPlaceholderText("Choisir une zone")
        for index in range(window.zone_picker.count()):
            self.zone.addItem(window.zone_picker.itemText(index), window.zone_picker.itemData(index))
        controls.addWidget(self.zone)
        mapping_actions = QHBoxLayout()
        self.save_button = QPushButton("Enregistrer l’affectation")
        self.save_button.clicked.connect(self.save_assignment)
        mapping_actions.addWidget(self.save_button, 1)
        self.swap_button = QPushButton("Échanger")
        self.swap_button.setAccessibleName("Échanger les identifiants LED")
        self.swap_button.clicked.connect(self.swap_assignments)
        mapping_actions.addWidget(self.swap_button)
        controls.addLayout(mapping_actions)
        self.key_power_button = QPushButton()
        self.key_power_button.clicked.connect(self.toggle_key_power)
        controls.addWidget(self.key_power_button)
        self.reset_button = QPushButton("Rétablir l’affectation d’origine")
        self.reset_button.clicked.connect(self.reset_assignment)
        controls.addWidget(self.reset_button)

        footer = QHBoxLayout()
        self.status = label("", "muted")
        self.status.setWordWrap(True)
        footer.addWidget(self.status, 1)
        close = QPushButton("Fermer")
        close.clicked.connect(self.accept)
        footer.addWidget(close)
        root.addLayout(footer)

        self.key.currentIndexChanged.connect(self.update_selection)
        self.led.valueChanged.connect(self.update_actions)
        self.zone.currentIndexChanged.connect(self.update_actions)
        if window.pid == 0x2108:
            self.select_key("14/5")
        self.update_selection()

    def select_key(self, position):
        index = self.key.findData(position)
        if index != -1:
            self.key.setCurrentIndex(index)

    def position_for_led(self, led):
        for position, binding in self.bindings.items():
            if binding["led"] == led:
                return position
        return next((position for position, hint in self.keyboard.led_hints.items()
                     if hint == led and position not in self.bindings), None)

    def led_for_position(self, position):
        binding = self.bindings.get(position)
        if binding:
            return binding["led"]
        hint = self.keyboard.led_hints.get(position)
        if hint is not None and self.position_for_led(hint) == position:
            return hint
        return None

    def update_key_labels(self):
        labels = None
        if self.led_ids_checkbox.isChecked():
            labels = {position: str(led) for position in self.keys
                      if (led := self.led_for_position(position)) is not None}
        self.keyboard.led_labels = labels
        self.keyboard.update()

    def swap_pair(self):
        position = self.key.currentData()
        led = self.led_for_position(position)
        other_led = self.led.value()
        if led is None or led == other_led:
            return None
        other_position = self.position_for_led(other_led)
        if other_position in self.keys and other_position != position:
            return (position, led), (other_position, other_led)
        return None

    def update_selection(self):
        position = self.key.currentData()
        assignment = self.bindings.get(position)
        if assignment:
            self.led.setValue(assignment["led"])
            state = "éteinte" if assignment.get("off") else "associée"
            self.status.setText(f"LED {assignment['led']} {state}.")
        else:
            hint = self.led_for_position(position)
            if hint is not None:
                self.led.setValue(hint)
            self.status.setText(f"LED proposée {hint}. Vérifiez la touche qui s’allume."
                                if hint is not None else "Parcourez les numéros pour trouver la LED.")
        zone, caption = self.keys[position]
        effective_zone = self.keyboard.effective_zone(zone, position, caption)
        self.zone.setCurrentIndex(self.zone.findData(effective_zone))
        self.keyboard.selected = effective_zone or None
        self.keyboard.selected_key = position
        self.keyboard.update()
        self.update_actions()

    def update_actions(self):
        number = self.led.value()
        self.previous_button.setEnabled(number > 0)
        self.next_button.setEnabled(number < LAST_LED)
        self.save_button.setEnabled(self.zone.currentData() is not None)
        pair = self.swap_pair()
        self.swap_button.setEnabled(pair is not None)
        if pair:
            other_position = pair[1][0]
            name = self.key.itemText(self.key.findData(other_position))
            self.swap_button.setToolTip(f"Échanger les identifiants avec {name}.")
        else:
            self.swap_button.setToolTip("Saisissez le numéro LED d’une autre touche identifiée.")
        assignment = self.bindings.get(self.key.currentData(), {})
        self.key_power_button.setText("Rallumer cette touche" if assignment.get("off")
                                      else "Éteindre cette touche")
        self.reset_button.setEnabled(bool(assignment))

    def choose_color(self):
        color = QColorDialog.getColor(QColor(self.color), self, "Couleur de test")
        if color.isValid():
            self.color = color.name()
            self.color_button.setIcon(swatch_icon(self.color))

    def test_led(self, step=0):
        number = self.led.value() + step
        self.led.setValue(number)
        self.restore_on_close = True
        self.run(["gui-led", "--pid", str(self.window.pid), "--led", str(number), "--color", self.color],
                 f"LED {number} testée. L’éclairage de l’aperçu reviendra à la fermeture.")

    def save_assignment(self):
        assignment = {"led": self.led.value(), "zone": self.zone.currentData()}
        if self.bindings.get(self.key.currentData(), {}).get("off"):
            assignment["off"] = True
        self.change_assignment(assignment)

    def swap_assignments(self):
        pair = self.swap_pair()
        if pair is None:
            return
        (position, led), (other_position, other_led) = pair
        args = ["gui-swap", "--pid", str(self.window.pid), "--key", position, "--led", str(led),
                "--other-key", other_position, "--other-led", str(other_led)]

        def update(output):
            try:
                bindings = tomllib.loads(output)["keys"]
            except (ValueError, KeyError):
                return "Mappage enregistré. Fermez le diagnostic et cliquez sur Actualiser."
            self.bindings.clear()
            self.bindings.update(bindings)
            self.refresh_after_mapping_change()

        self.run(args, f"Identifiants LED {led} et {other_led} échangés.", update)

    def toggle_key_power(self):
        saved = self.bindings.get(self.key.currentData(), {})
        if saved.get("off"):
            active = {name: value for name, value in saved.items() if name != "off"}
            self.change_assignment(active, "La touche reprend la couleur de sa zone à la fermeture.")
        else:
            muted = {"led": saved.get("led", self.led.value()), "off": True}
            if saved.get("zone"):
                muted["zone"] = saved["zone"]
            self.change_assignment(muted, "La touche sera éteinte à la fermeture.")

    def reset_assignment(self):
        self.change_assignment(None)

    def change_assignment(self, assignment, status=None):
        position = self.key.currentData()
        args = ["gui-map", "--pid", str(self.window.pid), "--key", position]
        if assignment:
            args.extend(["--led", str(assignment["led"])])
            if assignment.get("zone"):
                args.extend(["--zone", assignment["zone"]])
            if assignment.get("off"):
                args.append("--off")

        def update(_output):
            if assignment:
                self.bindings[position] = assignment
            else:
                self.bindings.pop(position, None)
            self.refresh_after_mapping_change()

        if status is None:
            status = "Affectation enregistrée." if assignment else "Affectation d’origine rétablie."
        self.run(args, status, update)

    def refresh_after_mapping_change(self):
        self.restore_on_close = True
        self.window.sync_preview()
        self.update_selection()
        self.update_key_labels()

    def run(self, args, status, update=None):
        self.setEnabled(False)

        def completed(success, stdout, stderr):
            self.setEnabled(True)
            message = (update(stdout) or status) if success and update else status
            self.status.setText(message if success else stderr)

        self.window.run(args, completed)

    def done(self, result):
        if self.window.finished is None:
            super().done(result)


def main():
    app = QApplication(["nzxt-lightctl"])
    app.setStyle("Fusion")
    app.setStyleSheet(STYLE)
    window = LightingWindow(sys.argv[1])
    window.show()
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
