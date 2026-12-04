//! Table des touches de libobs, générée depuis `libobs/obs-hotkeys.h`
//! (même ordre, donc mêmes valeurs que `enum obs_key`).

use crate::Key;

/// Nombre de touches (`OBS_KEY_LAST_VALUE`).
pub const KEY_COUNT: u32 = 636;

/// Noms des touches, indexés par leur valeur (`obs_key_names`).
pub(crate) static KEY_NAMES: [&str; 636] = [
    "OBS_KEY_NONE",
    "OBS_KEY_RETURN",
    "OBS_KEY_ENTER",
    "OBS_KEY_ESCAPE",
    "OBS_KEY_TAB",
    "OBS_KEY_BACKTAB",
    "OBS_KEY_BACKSPACE",
    "OBS_KEY_INSERT",
    "OBS_KEY_DELETE",
    "OBS_KEY_PAUSE",
    "OBS_KEY_PRINT",
    "OBS_KEY_SYSREQ",
    "OBS_KEY_CLEAR",
    "OBS_KEY_HOME",
    "OBS_KEY_END",
    "OBS_KEY_LEFT",
    "OBS_KEY_UP",
    "OBS_KEY_RIGHT",
    "OBS_KEY_DOWN",
    "OBS_KEY_PAGEUP",
    "OBS_KEY_PAGEDOWN",
    "OBS_KEY_SHIFT",
    "OBS_KEY_CONTROL",
    "OBS_KEY_META",
    "OBS_KEY_ALT",
    "OBS_KEY_ALTGR",
    "OBS_KEY_CAPSLOCK",
    "OBS_KEY_NUMLOCK",
    "OBS_KEY_SCROLLLOCK",
    "OBS_KEY_F1",
    "OBS_KEY_F2",
    "OBS_KEY_F3",
    "OBS_KEY_F4",
    "OBS_KEY_F5",
    "OBS_KEY_F6",
    "OBS_KEY_F7",
    "OBS_KEY_F8",
    "OBS_KEY_F9",
    "OBS_KEY_F10",
    "OBS_KEY_F11",
    "OBS_KEY_F12",
    "OBS_KEY_F13",
    "OBS_KEY_F14",
    "OBS_KEY_F15",
    "OBS_KEY_F16",
    "OBS_KEY_F17",
    "OBS_KEY_F18",
    "OBS_KEY_F19",
    "OBS_KEY_F20",
    "OBS_KEY_F21",
    "OBS_KEY_F22",
    "OBS_KEY_F23",
    "OBS_KEY_F24",
    "OBS_KEY_F25",
    "OBS_KEY_F26",
    "OBS_KEY_F27",
    "OBS_KEY_F28",
    "OBS_KEY_F29",
    "OBS_KEY_F30",
    "OBS_KEY_F31",
    "OBS_KEY_F32",
    "OBS_KEY_F33",
    "OBS_KEY_F34",
    "OBS_KEY_F35",
    "OBS_KEY_MENU",
    "OBS_KEY_HYPER_L",
    "OBS_KEY_HYPER_R",
    "OBS_KEY_HELP",
    "OBS_KEY_DIRECTION_L",
    "OBS_KEY_DIRECTION_R",
    "OBS_KEY_SPACE",
    "OBS_KEY_EXCLAM",
    "OBS_KEY_QUOTEDBL",
    "OBS_KEY_NUMBERSIGN",
    "OBS_KEY_DOLLAR",
    "OBS_KEY_PERCENT",
    "OBS_KEY_AMPERSAND",
    "OBS_KEY_APOSTROPHE",
    "OBS_KEY_PARENLEFT",
    "OBS_KEY_PARENRIGHT",
    "OBS_KEY_ASTERISK",
    "OBS_KEY_PLUS",
    "OBS_KEY_COMMA",
    "OBS_KEY_MINUS",
    "OBS_KEY_PERIOD",
    "OBS_KEY_SLASH",
    "OBS_KEY_0",
    "OBS_KEY_1",
    "OBS_KEY_2",
    "OBS_KEY_3",
    "OBS_KEY_4",
    "OBS_KEY_5",
    "OBS_KEY_6",
    "OBS_KEY_7",
    "OBS_KEY_8",
    "OBS_KEY_9",
    "OBS_KEY_NUMEQUAL",
    "OBS_KEY_NUMASTERISK",
    "OBS_KEY_NUMPLUS",
    "OBS_KEY_NUMCOMMA",
    "OBS_KEY_NUMMINUS",
    "OBS_KEY_NUMPERIOD",
    "OBS_KEY_NUMSLASH",
    "OBS_KEY_NUM0",
    "OBS_KEY_NUM1",
    "OBS_KEY_NUM2",
    "OBS_KEY_NUM3",
    "OBS_KEY_NUM4",
    "OBS_KEY_NUM5",
    "OBS_KEY_NUM6",
    "OBS_KEY_NUM7",
    "OBS_KEY_NUM8",
    "OBS_KEY_NUM9",
    "OBS_KEY_COLON",
    "OBS_KEY_SEMICOLON",
    "OBS_KEY_QUOTE",
    "OBS_KEY_LESS",
    "OBS_KEY_EQUAL",
    "OBS_KEY_GREATER",
    "OBS_KEY_QUESTION",
    "OBS_KEY_AT",
    "OBS_KEY_A",
    "OBS_KEY_B",
    "OBS_KEY_C",
    "OBS_KEY_D",
    "OBS_KEY_E",
    "OBS_KEY_F",
    "OBS_KEY_G",
    "OBS_KEY_H",
    "OBS_KEY_I",
    "OBS_KEY_J",
    "OBS_KEY_K",
    "OBS_KEY_L",
    "OBS_KEY_M",
    "OBS_KEY_N",
    "OBS_KEY_O",
    "OBS_KEY_P",
    "OBS_KEY_Q",
    "OBS_KEY_R",
    "OBS_KEY_S",
    "OBS_KEY_T",
    "OBS_KEY_U",
    "OBS_KEY_V",
    "OBS_KEY_W",
    "OBS_KEY_X",
    "OBS_KEY_Y",
    "OBS_KEY_Z",
    "OBS_KEY_BRACKETLEFT",
    "OBS_KEY_BACKSLASH",
    "OBS_KEY_BRACKETRIGHT",
    "OBS_KEY_ASCIICIRCUM",
    "OBS_KEY_UNDERSCORE",
    "OBS_KEY_QUOTELEFT",
    "OBS_KEY_BRACELEFT",
    "OBS_KEY_BAR",
    "OBS_KEY_BRACERIGHT",
    "OBS_KEY_ASCIITILDE",
    "OBS_KEY_NOBREAKSPACE",
    "OBS_KEY_EXCLAMDOWN",
    "OBS_KEY_CENT",
    "OBS_KEY_STERLING",
    "OBS_KEY_CURRENCY",
    "OBS_KEY_YEN",
    "OBS_KEY_BROKENBAR",
    "OBS_KEY_SECTION",
    "OBS_KEY_DIAERESIS",
    "OBS_KEY_COPYRIGHT",
    "OBS_KEY_ORDFEMININE",
    "OBS_KEY_GUILLEMOTLEFT",
    "OBS_KEY_NOTSIGN",
    "OBS_KEY_HYPHEN",
    "OBS_KEY_REGISTERED",
    "OBS_KEY_MACRON",
    "OBS_KEY_DEGREE",
    "OBS_KEY_PLUSMINUS",
    "OBS_KEY_TWOSUPERIOR",
    "OBS_KEY_THREESUPERIOR",
    "OBS_KEY_ACUTE",
    "OBS_KEY_MU",
    "OBS_KEY_PARAGRAPH",
    "OBS_KEY_PERIODCENTERED",
    "OBS_KEY_CEDILLA",
    "OBS_KEY_ONESUPERIOR",
    "OBS_KEY_MASCULINE",
    "OBS_KEY_GUILLEMOTRIGHT",
    "OBS_KEY_ONEQUARTER",
    "OBS_KEY_ONEHALF",
    "OBS_KEY_THREEQUARTERS",
    "OBS_KEY_QUESTIONDOWN",
    "OBS_KEY_AGRAVE",
    "OBS_KEY_AACUTE",
    "OBS_KEY_ACIRCUMFLEX",
    "OBS_KEY_ATILDE",
    "OBS_KEY_ADIAERESIS",
    "OBS_KEY_ARING",
    "OBS_KEY_AE",
    "OBS_KEY_CCEDILLA",
    "OBS_KEY_EGRAVE",
    "OBS_KEY_EACUTE",
    "OBS_KEY_ECIRCUMFLEX",
    "OBS_KEY_EDIAERESIS",
    "OBS_KEY_IGRAVE",
    "OBS_KEY_IACUTE",
    "OBS_KEY_ICIRCUMFLEX",
    "OBS_KEY_IDIAERESIS",
    "OBS_KEY_ETH",
    "OBS_KEY_NTILDE",
    "OBS_KEY_OGRAVE",
    "OBS_KEY_OACUTE",
    "OBS_KEY_OCIRCUMFLEX",
    "OBS_KEY_OTILDE",
    "OBS_KEY_ODIAERESIS",
    "OBS_KEY_MULTIPLY",
    "OBS_KEY_OOBLIQUE",
    "OBS_KEY_UGRAVE",
    "OBS_KEY_UACUTE",
    "OBS_KEY_UCIRCUMFLEX",
    "OBS_KEY_UDIAERESIS",
    "OBS_KEY_YACUTE",
    "OBS_KEY_THORN",
    "OBS_KEY_SSHARP",
    "OBS_KEY_DIVISION",
    "OBS_KEY_YDIAERESIS",
    "OBS_KEY_MULTI_KEY",
    "OBS_KEY_CODEINPUT",
    "OBS_KEY_SINGLECANDIDATE",
    "OBS_KEY_MULTIPLECANDIDATE",
    "OBS_KEY_PREVIOUSCANDIDATE",
    "OBS_KEY_MODE_SWITCH",
    "OBS_KEY_KANJI",
    "OBS_KEY_MUHENKAN",
    "OBS_KEY_HENKAN",
    "OBS_KEY_ROMAJI",
    "OBS_KEY_HIRAGANA",
    "OBS_KEY_KATAKANA",
    "OBS_KEY_HIRAGANA_KATAKANA",
    "OBS_KEY_ZENKAKU",
    "OBS_KEY_HANKAKU",
    "OBS_KEY_ZENKAKU_HANKAKU",
    "OBS_KEY_TOUROKU",
    "OBS_KEY_MASSYO",
    "OBS_KEY_KANA_LOCK",
    "OBS_KEY_KANA_SHIFT",
    "OBS_KEY_EISU_SHIFT",
    "OBS_KEY_EISU_TOGGLE",
    "OBS_KEY_HANGUL",
    "OBS_KEY_HANGUL_START",
    "OBS_KEY_HANGUL_END",
    "OBS_KEY_HANGUL_HANJA",
    "OBS_KEY_HANGUL_JAMO",
    "OBS_KEY_HANGUL_ROMAJA",
    "OBS_KEY_HANGUL_JEONJA",
    "OBS_KEY_HANGUL_BANJA",
    "OBS_KEY_HANGUL_PREHANJA",
    "OBS_KEY_HANGUL_POSTHANJA",
    "OBS_KEY_HANGUL_SPECIAL",
    "OBS_KEY_DEAD_GRAVE",
    "OBS_KEY_DEAD_ACUTE",
    "OBS_KEY_DEAD_CIRCUMFLEX",
    "OBS_KEY_DEAD_TILDE",
    "OBS_KEY_DEAD_MACRON",
    "OBS_KEY_DEAD_BREVE",
    "OBS_KEY_DEAD_ABOVEDOT",
    "OBS_KEY_DEAD_DIAERESIS",
    "OBS_KEY_DEAD_ABOVERING",
    "OBS_KEY_DEAD_DOUBLEACUTE",
    "OBS_KEY_DEAD_CARON",
    "OBS_KEY_DEAD_CEDILLA",
    "OBS_KEY_DEAD_OGONEK",
    "OBS_KEY_DEAD_IOTA",
    "OBS_KEY_DEAD_VOICED_SOUND",
    "OBS_KEY_DEAD_SEMIVOICED_SOUND",
    "OBS_KEY_DEAD_BELOWDOT",
    "OBS_KEY_DEAD_HOOK",
    "OBS_KEY_DEAD_HORN",
    "OBS_KEY_BACK",
    "OBS_KEY_FORWARD",
    "OBS_KEY_STOP",
    "OBS_KEY_REFRESH",
    "OBS_KEY_VOLUMEDOWN",
    "OBS_KEY_VOLUMEMUTE",
    "OBS_KEY_VOLUMEUP",
    "OBS_KEY_BASSBOOST",
    "OBS_KEY_BASSUP",
    "OBS_KEY_BASSDOWN",
    "OBS_KEY_TREBLEUP",
    "OBS_KEY_TREBLEDOWN",
    "OBS_KEY_MEDIAPLAY",
    "OBS_KEY_MEDIASTOP",
    "OBS_KEY_MEDIAPREVIOUS",
    "OBS_KEY_MEDIANEXT",
    "OBS_KEY_MEDIARECORD",
    "OBS_KEY_MEDIAPAUSE",
    "OBS_KEY_MEDIATOGGLEPLAYPAUSE",
    "OBS_KEY_HOMEPAGE",
    "OBS_KEY_FAVORITES",
    "OBS_KEY_SEARCH",
    "OBS_KEY_STANDBY",
    "OBS_KEY_OPENURL",
    "OBS_KEY_LAUNCHMAIL",
    "OBS_KEY_LAUNCHMEDIA",
    "OBS_KEY_LAUNCH0",
    "OBS_KEY_LAUNCH1",
    "OBS_KEY_LAUNCH2",
    "OBS_KEY_LAUNCH3",
    "OBS_KEY_LAUNCH4",
    "OBS_KEY_LAUNCH5",
    "OBS_KEY_LAUNCH6",
    "OBS_KEY_LAUNCH7",
    "OBS_KEY_LAUNCH8",
    "OBS_KEY_LAUNCH9",
    "OBS_KEY_LAUNCHA",
    "OBS_KEY_LAUNCHB",
    "OBS_KEY_LAUNCHC",
    "OBS_KEY_LAUNCHD",
    "OBS_KEY_LAUNCHE",
    "OBS_KEY_LAUNCHF",
    "OBS_KEY_LAUNCHG",
    "OBS_KEY_LAUNCHH",
    "OBS_KEY_MONBRIGHTNESSUP",
    "OBS_KEY_MONBRIGHTNESSDOWN",
    "OBS_KEY_KEYBOARDLIGHTONOFF",
    "OBS_KEY_KEYBOARDBRIGHTNESSUP",
    "OBS_KEY_KEYBOARDBRIGHTNESSDOWN",
    "OBS_KEY_POWEROFF",
    "OBS_KEY_WAKEUP",
    "OBS_KEY_EJECT",
    "OBS_KEY_SCREENSAVER",
    "OBS_KEY_WWW",
    "OBS_KEY_MEMO",
    "OBS_KEY_LIGHTBULB",
    "OBS_KEY_SHOP",
    "OBS_KEY_HISTORY",
    "OBS_KEY_ADDFAVORITE",
    "OBS_KEY_HOTLINKS",
    "OBS_KEY_BRIGHTNESSADJUST",
    "OBS_KEY_FINANCE",
    "OBS_KEY_COMMUNITY",
    "OBS_KEY_AUDIOREWIND",
    "OBS_KEY_BACKFORWARD",
    "OBS_KEY_APPLICATIONLEFT",
    "OBS_KEY_APPLICATIONRIGHT",
    "OBS_KEY_BOOK",
    "OBS_KEY_CD",
    "OBS_KEY_CALCULATOR",
    "OBS_KEY_TODOLIST",
    "OBS_KEY_CLEARGRAB",
    "OBS_KEY_CLOSE",
    "OBS_KEY_COPY",
    "OBS_KEY_CUT",
    "OBS_KEY_DISPLAY",
    "OBS_KEY_DOS",
    "OBS_KEY_DOCUMENTS",
    "OBS_KEY_EXCEL",
    "OBS_KEY_EXPLORER",
    "OBS_KEY_GAME",
    "OBS_KEY_GO",
    "OBS_KEY_ITOUCH",
    "OBS_KEY_LOGOFF",
    "OBS_KEY_MARKET",
    "OBS_KEY_MEETING",
    "OBS_KEY_MENUKB",
    "OBS_KEY_MENUPB",
    "OBS_KEY_MYSITES",
    "OBS_KEY_NEWS",
    "OBS_KEY_OFFICEHOME",
    "OBS_KEY_OPTION",
    "OBS_KEY_PASTE",
    "OBS_KEY_PHONE",
    "OBS_KEY_CALENDAR",
    "OBS_KEY_REPLY",
    "OBS_KEY_RELOAD",
    "OBS_KEY_ROTATEWINDOWS",
    "OBS_KEY_ROTATIONPB",
    "OBS_KEY_ROTATIONKB",
    "OBS_KEY_SAVE",
    "OBS_KEY_SEND",
    "OBS_KEY_SPELL",
    "OBS_KEY_SPLITSCREEN",
    "OBS_KEY_SUPPORT",
    "OBS_KEY_TASKPANE",
    "OBS_KEY_TERMINAL",
    "OBS_KEY_TOOLS",
    "OBS_KEY_TRAVEL",
    "OBS_KEY_VIDEO",
    "OBS_KEY_WORD",
    "OBS_KEY_XFER",
    "OBS_KEY_ZOOMIN",
    "OBS_KEY_ZOOMOUT",
    "OBS_KEY_AWAY",
    "OBS_KEY_MESSENGER",
    "OBS_KEY_WEBCAM",
    "OBS_KEY_MAILFORWARD",
    "OBS_KEY_PICTURES",
    "OBS_KEY_MUSIC",
    "OBS_KEY_BATTERY",
    "OBS_KEY_BLUETOOTH",
    "OBS_KEY_WLAN",
    "OBS_KEY_UWB",
    "OBS_KEY_AUDIOFORWARD",
    "OBS_KEY_AUDIOREPEAT",
    "OBS_KEY_AUDIORANDOMPLAY",
    "OBS_KEY_SUBTITLE",
    "OBS_KEY_AUDIOCYCLETRACK",
    "OBS_KEY_TIME",
    "OBS_KEY_HIBERNATE",
    "OBS_KEY_VIEW",
    "OBS_KEY_TOPMENU",
    "OBS_KEY_POWERDOWN",
    "OBS_KEY_SUSPEND",
    "OBS_KEY_CONTRASTADJUST",
    "OBS_KEY_MEDIALAST",
    "OBS_KEY_CALL",
    "OBS_KEY_CAMERA",
    "OBS_KEY_CAMERAFOCUS",
    "OBS_KEY_CONTEXT1",
    "OBS_KEY_CONTEXT2",
    "OBS_KEY_CONTEXT3",
    "OBS_KEY_CONTEXT4",
    "OBS_KEY_FLIP",
    "OBS_KEY_HANGUP",
    "OBS_KEY_NO",
    "OBS_KEY_SELECT",
    "OBS_KEY_YES",
    "OBS_KEY_TOGGLECALLHANGUP",
    "OBS_KEY_VOICEDIAL",
    "OBS_KEY_LASTNUMBERREDIAL",
    "OBS_KEY_EXECUTE",
    "OBS_KEY_PRINTER",
    "OBS_KEY_PLAY",
    "OBS_KEY_SLEEP",
    "OBS_KEY_ZOOM",
    "OBS_KEY_CANCEL",
    "OBS_KEY_MOUSE1",
    "OBS_KEY_MOUSE2",
    "OBS_KEY_MOUSE3",
    "OBS_KEY_MOUSE4",
    "OBS_KEY_MOUSE5",
    "OBS_KEY_MOUSE6",
    "OBS_KEY_MOUSE7",
    "OBS_KEY_MOUSE8",
    "OBS_KEY_MOUSE9",
    "OBS_KEY_MOUSE10",
    "OBS_KEY_MOUSE11",
    "OBS_KEY_MOUSE12",
    "OBS_KEY_MOUSE13",
    "OBS_KEY_MOUSE14",
    "OBS_KEY_MOUSE15",
    "OBS_KEY_MOUSE16",
    "OBS_KEY_MOUSE17",
    "OBS_KEY_MOUSE18",
    "OBS_KEY_MOUSE19",
    "OBS_KEY_MOUSE20",
    "OBS_KEY_MOUSE21",
    "OBS_KEY_MOUSE22",
    "OBS_KEY_MOUSE23",
    "OBS_KEY_MOUSE24",
    "OBS_KEY_MOUSE25",
    "OBS_KEY_MOUSE26",
    "OBS_KEY_MOUSE27",
    "OBS_KEY_MOUSE28",
    "OBS_KEY_MOUSE29",
    "OBS_KEY_BACKSLASH_RT102",
    "OBS_KEY_OPEN",
    "OBS_KEY_FIND",
    "OBS_KEY_REDO",
    "OBS_KEY_UNDO",
    "OBS_KEY_FRONT",
    "OBS_KEY_PROPS",
    "OBS_KEY_VK_CANCEL",
    "OBS_KEY_0x07",
    "OBS_KEY_0x0A",
    "OBS_KEY_0x0B",
    "OBS_KEY_0x0E",
    "OBS_KEY_0x0F",
    "OBS_KEY_0x16",
    "OBS_KEY_VK_JUNJA",
    "OBS_KEY_VK_FINAL",
    "OBS_KEY_0x1A",
    "OBS_KEY_VK_ACCEPT",
    "OBS_KEY_VK_MODECHANGE",
    "OBS_KEY_VK_SELECT",
    "OBS_KEY_VK_PRINT",
    "OBS_KEY_VK_EXECUTE",
    "OBS_KEY_VK_HELP",
    "OBS_KEY_0x30",
    "OBS_KEY_0x31",
    "OBS_KEY_0x32",
    "OBS_KEY_0x33",
    "OBS_KEY_0x34",
    "OBS_KEY_0x35",
    "OBS_KEY_0x36",
    "OBS_KEY_0x37",
    "OBS_KEY_0x38",
    "OBS_KEY_0x39",
    "OBS_KEY_0x3A",
    "OBS_KEY_0x3B",
    "OBS_KEY_0x3C",
    "OBS_KEY_0x3D",
    "OBS_KEY_0x3E",
    "OBS_KEY_0x3F",
    "OBS_KEY_0x40",
    "OBS_KEY_0x41",
    "OBS_KEY_0x42",
    "OBS_KEY_0x43",
    "OBS_KEY_0x44",
    "OBS_KEY_0x45",
    "OBS_KEY_0x46",
    "OBS_KEY_0x47",
    "OBS_KEY_0x48",
    "OBS_KEY_0x49",
    "OBS_KEY_0x4A",
    "OBS_KEY_0x4B",
    "OBS_KEY_0x4C",
    "OBS_KEY_0x4D",
    "OBS_KEY_0x4E",
    "OBS_KEY_0x4F",
    "OBS_KEY_0x50",
    "OBS_KEY_0x51",
    "OBS_KEY_0x52",
    "OBS_KEY_0x53",
    "OBS_KEY_0x54",
    "OBS_KEY_0x55",
    "OBS_KEY_0x56",
    "OBS_KEY_0x57",
    "OBS_KEY_0x58",
    "OBS_KEY_0x59",
    "OBS_KEY_0x5A",
    "OBS_KEY_VK_LWIN",
    "OBS_KEY_VK_RWIN",
    "OBS_KEY_VK_APPS",
    "OBS_KEY_0x5E",
    "OBS_KEY_VK_SLEEP",
    "OBS_KEY_VK_SEPARATOR",
    "OBS_KEY_0x88",
    "OBS_KEY_0x89",
    "OBS_KEY_0x8A",
    "OBS_KEY_0x8B",
    "OBS_KEY_0x8C",
    "OBS_KEY_0x8D",
    "OBS_KEY_0x8E",
    "OBS_KEY_0x8F",
    "OBS_KEY_VK_OEM_FJ_JISHO",
    "OBS_KEY_VK_OEM_FJ_LOYA",
    "OBS_KEY_VK_OEM_FJ_ROYA",
    "OBS_KEY_0x97",
    "OBS_KEY_0x98",
    "OBS_KEY_0x99",
    "OBS_KEY_0x9A",
    "OBS_KEY_0x9B",
    "OBS_KEY_0x9C",
    "OBS_KEY_0x9D",
    "OBS_KEY_0x9E",
    "OBS_KEY_0x9F",
    "OBS_KEY_VK_LSHIFT",
    "OBS_KEY_VK_RSHIFT",
    "OBS_KEY_VK_LCONTROL",
    "OBS_KEY_VK_RCONTROL",
    "OBS_KEY_VK_LMENU",
    "OBS_KEY_VK_RMENU",
    "OBS_KEY_VK_BROWSER_BACK",
    "OBS_KEY_VK_BROWSER_FORWARD",
    "OBS_KEY_VK_BROWSER_REFRESH",
    "OBS_KEY_VK_BROWSER_STOP",
    "OBS_KEY_VK_BROWSER_SEARCH",
    "OBS_KEY_VK_BROWSER_FAVORITES",
    "OBS_KEY_VK_BROWSER_HOME",
    "OBS_KEY_VK_VOLUME_MUTE",
    "OBS_KEY_VK_VOLUME_DOWN",
    "OBS_KEY_VK_VOLUME_UP",
    "OBS_KEY_VK_MEDIA_NEXT_TRACK",
    "OBS_KEY_VK_MEDIA_PREV_TRACK",
    "OBS_KEY_VK_MEDIA_STOP",
    "OBS_KEY_VK_MEDIA_PLAY_PAUSE",
    "OBS_KEY_VK_LAUNCH_MAIL",
    "OBS_KEY_VK_LAUNCH_MEDIA_SELECT",
    "OBS_KEY_VK_LAUNCH_APP1",
    "OBS_KEY_VK_LAUNCH_APP2",
    "OBS_KEY_0xB8",
    "OBS_KEY_0xB9",
    "OBS_KEY_0xC1",
    "OBS_KEY_0xC2",
    "OBS_KEY_0xC3",
    "OBS_KEY_0xC4",
    "OBS_KEY_0xC5",
    "OBS_KEY_0xC6",
    "OBS_KEY_0xC7",
    "OBS_KEY_0xC8",
    "OBS_KEY_0xC9",
    "OBS_KEY_0xCA",
    "OBS_KEY_0xCB",
    "OBS_KEY_0xCC",
    "OBS_KEY_0xCD",
    "OBS_KEY_0xCE",
    "OBS_KEY_0xCF",
    "OBS_KEY_0xD0",
    "OBS_KEY_0xD1",
    "OBS_KEY_0xD2",
    "OBS_KEY_0xD3",
    "OBS_KEY_0xD4",
    "OBS_KEY_0xD5",
    "OBS_KEY_0xD6",
    "OBS_KEY_0xD7",
    "OBS_KEY_0xD8",
    "OBS_KEY_0xD9",
    "OBS_KEY_0xDA",
    "OBS_KEY_VK_OEM_8",
    "OBS_KEY_0xE0",
    "OBS_KEY_VK_OEM_AX",
    "OBS_KEY_VK_ICO_HELP",
    "OBS_KEY_VK_ICO_00",
    "OBS_KEY_VK_PROCESSKEY",
    "OBS_KEY_VK_ICO_CLEAR",
    "OBS_KEY_VK_PACKET",
    "OBS_KEY_0xE8",
    "OBS_KEY_VK_OEM_RESET",
    "OBS_KEY_VK_OEM_JUMP",
    "OBS_KEY_VK_OEM_PA1",
    "OBS_KEY_VK_OEM_PA2",
    "OBS_KEY_VK_OEM_PA3",
    "OBS_KEY_VK_OEM_WSCTRL",
    "OBS_KEY_VK_OEM_CUSEL",
    "OBS_KEY_VK_OEM_ATTN",
    "OBS_KEY_VK_OEM_FINISH",
    "OBS_KEY_VK_OEM_COPY",
    "OBS_KEY_VK_OEM_AUTO",
    "OBS_KEY_VK_OEM_ENLW",
    "OBS_KEY_VK_ATTN",
    "OBS_KEY_VK_CRSEL",
    "OBS_KEY_VK_EXSEL",
    "OBS_KEY_VK_EREOF",
    "OBS_KEY_VK_PLAY",
    "OBS_KEY_VK_ZOOM",
    "OBS_KEY_VK_NONAME",
    "OBS_KEY_VK_PA1",
    "OBS_KEY_VK_OEM_CLEAR",
];

#[allow(missing_docs, non_upper_case_globals)]
impl Key {
    pub const NONE: Key = Key(0);
    pub const RETURN: Key = Key(1);
    pub const ENTER: Key = Key(2);
    pub const ESCAPE: Key = Key(3);
    pub const TAB: Key = Key(4);
    pub const BACKTAB: Key = Key(5);
    pub const BACKSPACE: Key = Key(6);
    pub const INSERT: Key = Key(7);
    pub const DELETE: Key = Key(8);
    pub const PAUSE: Key = Key(9);
    pub const PRINT: Key = Key(10);
    pub const SYSREQ: Key = Key(11);
    pub const CLEAR: Key = Key(12);
    pub const HOME: Key = Key(13);
    pub const END: Key = Key(14);
    pub const LEFT: Key = Key(15);
    pub const UP: Key = Key(16);
    pub const RIGHT: Key = Key(17);
    pub const DOWN: Key = Key(18);
    pub const PAGEUP: Key = Key(19);
    pub const PAGEDOWN: Key = Key(20);
    pub const SHIFT: Key = Key(21);
    pub const CONTROL: Key = Key(22);
    pub const META: Key = Key(23);
    pub const ALT: Key = Key(24);
    pub const ALTGR: Key = Key(25);
    pub const CAPSLOCK: Key = Key(26);
    pub const NUMLOCK: Key = Key(27);
    pub const SCROLLLOCK: Key = Key(28);
    pub const F1: Key = Key(29);
    pub const F2: Key = Key(30);
    pub const F3: Key = Key(31);
    pub const F4: Key = Key(32);
    pub const F5: Key = Key(33);
    pub const F6: Key = Key(34);
    pub const F7: Key = Key(35);
    pub const F8: Key = Key(36);
    pub const F9: Key = Key(37);
    pub const F10: Key = Key(38);
    pub const F11: Key = Key(39);
    pub const F12: Key = Key(40);
    pub const F13: Key = Key(41);
    pub const F14: Key = Key(42);
    pub const F15: Key = Key(43);
    pub const F16: Key = Key(44);
    pub const F17: Key = Key(45);
    pub const F18: Key = Key(46);
    pub const F19: Key = Key(47);
    pub const F20: Key = Key(48);
    pub const F21: Key = Key(49);
    pub const F22: Key = Key(50);
    pub const F23: Key = Key(51);
    pub const F24: Key = Key(52);
    pub const F25: Key = Key(53);
    pub const F26: Key = Key(54);
    pub const F27: Key = Key(55);
    pub const F28: Key = Key(56);
    pub const F29: Key = Key(57);
    pub const F30: Key = Key(58);
    pub const F31: Key = Key(59);
    pub const F32: Key = Key(60);
    pub const F33: Key = Key(61);
    pub const F34: Key = Key(62);
    pub const F35: Key = Key(63);
    pub const MENU: Key = Key(64);
    pub const HYPER_L: Key = Key(65);
    pub const HYPER_R: Key = Key(66);
    pub const HELP: Key = Key(67);
    pub const DIRECTION_L: Key = Key(68);
    pub const DIRECTION_R: Key = Key(69);
    pub const SPACE: Key = Key(70);
    pub const EXCLAM: Key = Key(71);
    pub const QUOTEDBL: Key = Key(72);
    pub const NUMBERSIGN: Key = Key(73);
    pub const DOLLAR: Key = Key(74);
    pub const PERCENT: Key = Key(75);
    pub const AMPERSAND: Key = Key(76);
    pub const APOSTROPHE: Key = Key(77);
    pub const PARENLEFT: Key = Key(78);
    pub const PARENRIGHT: Key = Key(79);
    pub const ASTERISK: Key = Key(80);
    pub const PLUS: Key = Key(81);
    pub const COMMA: Key = Key(82);
    pub const MINUS: Key = Key(83);
    pub const PERIOD: Key = Key(84);
    pub const SLASH: Key = Key(85);
    pub const DIGIT_0: Key = Key(86);
    pub const DIGIT_1: Key = Key(87);
    pub const DIGIT_2: Key = Key(88);
    pub const DIGIT_3: Key = Key(89);
    pub const DIGIT_4: Key = Key(90);
    pub const DIGIT_5: Key = Key(91);
    pub const DIGIT_6: Key = Key(92);
    pub const DIGIT_7: Key = Key(93);
    pub const DIGIT_8: Key = Key(94);
    pub const DIGIT_9: Key = Key(95);
    pub const NUMEQUAL: Key = Key(96);
    pub const NUMASTERISK: Key = Key(97);
    pub const NUMPLUS: Key = Key(98);
    pub const NUMCOMMA: Key = Key(99);
    pub const NUMMINUS: Key = Key(100);
    pub const NUMPERIOD: Key = Key(101);
    pub const NUMSLASH: Key = Key(102);
    pub const NUM0: Key = Key(103);
    pub const NUM1: Key = Key(104);
    pub const NUM2: Key = Key(105);
    pub const NUM3: Key = Key(106);
    pub const NUM4: Key = Key(107);
    pub const NUM5: Key = Key(108);
    pub const NUM6: Key = Key(109);
    pub const NUM7: Key = Key(110);
    pub const NUM8: Key = Key(111);
    pub const NUM9: Key = Key(112);
    pub const COLON: Key = Key(113);
    pub const SEMICOLON: Key = Key(114);
    pub const QUOTE: Key = Key(115);
    pub const LESS: Key = Key(116);
    pub const EQUAL: Key = Key(117);
    pub const GREATER: Key = Key(118);
    pub const QUESTION: Key = Key(119);
    pub const AT: Key = Key(120);
    pub const A: Key = Key(121);
    pub const B: Key = Key(122);
    pub const C: Key = Key(123);
    pub const D: Key = Key(124);
    pub const E: Key = Key(125);
    pub const F: Key = Key(126);
    pub const G: Key = Key(127);
    pub const H: Key = Key(128);
    pub const I: Key = Key(129);
    pub const J: Key = Key(130);
    pub const K: Key = Key(131);
    pub const L: Key = Key(132);
    pub const M: Key = Key(133);
    pub const N: Key = Key(134);
    pub const O: Key = Key(135);
    pub const P: Key = Key(136);
    pub const Q: Key = Key(137);
    pub const R: Key = Key(138);
    pub const S: Key = Key(139);
    pub const T: Key = Key(140);
    pub const U: Key = Key(141);
    pub const V: Key = Key(142);
    pub const W: Key = Key(143);
    pub const X: Key = Key(144);
    pub const Y: Key = Key(145);
    pub const Z: Key = Key(146);
    pub const BRACKETLEFT: Key = Key(147);
    pub const BACKSLASH: Key = Key(148);
    pub const BRACKETRIGHT: Key = Key(149);
    pub const ASCIICIRCUM: Key = Key(150);
    pub const UNDERSCORE: Key = Key(151);
    pub const QUOTELEFT: Key = Key(152);
    pub const BRACELEFT: Key = Key(153);
    pub const BAR: Key = Key(154);
    pub const BRACERIGHT: Key = Key(155);
    pub const ASCIITILDE: Key = Key(156);
    pub const NOBREAKSPACE: Key = Key(157);
    pub const EXCLAMDOWN: Key = Key(158);
    pub const CENT: Key = Key(159);
    pub const STERLING: Key = Key(160);
    pub const CURRENCY: Key = Key(161);
    pub const YEN: Key = Key(162);
    pub const BROKENBAR: Key = Key(163);
    pub const SECTION: Key = Key(164);
    pub const DIAERESIS: Key = Key(165);
    pub const COPYRIGHT: Key = Key(166);
    pub const ORDFEMININE: Key = Key(167);
    pub const GUILLEMOTLEFT: Key = Key(168);
    pub const NOTSIGN: Key = Key(169);
    pub const HYPHEN: Key = Key(170);
    pub const REGISTERED: Key = Key(171);
    pub const MACRON: Key = Key(172);
    pub const DEGREE: Key = Key(173);
    pub const PLUSMINUS: Key = Key(174);
    pub const TWOSUPERIOR: Key = Key(175);
    pub const THREESUPERIOR: Key = Key(176);
    pub const ACUTE: Key = Key(177);
    pub const MU: Key = Key(178);
    pub const PARAGRAPH: Key = Key(179);
    pub const PERIODCENTERED: Key = Key(180);
    pub const CEDILLA: Key = Key(181);
    pub const ONESUPERIOR: Key = Key(182);
    pub const MASCULINE: Key = Key(183);
    pub const GUILLEMOTRIGHT: Key = Key(184);
    pub const ONEQUARTER: Key = Key(185);
    pub const ONEHALF: Key = Key(186);
    pub const THREEQUARTERS: Key = Key(187);
    pub const QUESTIONDOWN: Key = Key(188);
    pub const AGRAVE: Key = Key(189);
    pub const AACUTE: Key = Key(190);
    pub const ACIRCUMFLEX: Key = Key(191);
    pub const ATILDE: Key = Key(192);
    pub const ADIAERESIS: Key = Key(193);
    pub const ARING: Key = Key(194);
    pub const AE: Key = Key(195);
    pub const CCEDILLA: Key = Key(196);
    pub const EGRAVE: Key = Key(197);
    pub const EACUTE: Key = Key(198);
    pub const ECIRCUMFLEX: Key = Key(199);
    pub const EDIAERESIS: Key = Key(200);
    pub const IGRAVE: Key = Key(201);
    pub const IACUTE: Key = Key(202);
    pub const ICIRCUMFLEX: Key = Key(203);
    pub const IDIAERESIS: Key = Key(204);
    pub const ETH: Key = Key(205);
    pub const NTILDE: Key = Key(206);
    pub const OGRAVE: Key = Key(207);
    pub const OACUTE: Key = Key(208);
    pub const OCIRCUMFLEX: Key = Key(209);
    pub const OTILDE: Key = Key(210);
    pub const ODIAERESIS: Key = Key(211);
    pub const MULTIPLY: Key = Key(212);
    pub const OOBLIQUE: Key = Key(213);
    pub const UGRAVE: Key = Key(214);
    pub const UACUTE: Key = Key(215);
    pub const UCIRCUMFLEX: Key = Key(216);
    pub const UDIAERESIS: Key = Key(217);
    pub const YACUTE: Key = Key(218);
    pub const THORN: Key = Key(219);
    pub const SSHARP: Key = Key(220);
    pub const DIVISION: Key = Key(221);
    pub const YDIAERESIS: Key = Key(222);
    pub const MULTI_KEY: Key = Key(223);
    pub const CODEINPUT: Key = Key(224);
    pub const SINGLECANDIDATE: Key = Key(225);
    pub const MULTIPLECANDIDATE: Key = Key(226);
    pub const PREVIOUSCANDIDATE: Key = Key(227);
    pub const MODE_SWITCH: Key = Key(228);
    pub const KANJI: Key = Key(229);
    pub const MUHENKAN: Key = Key(230);
    pub const HENKAN: Key = Key(231);
    pub const ROMAJI: Key = Key(232);
    pub const HIRAGANA: Key = Key(233);
    pub const KATAKANA: Key = Key(234);
    pub const HIRAGANA_KATAKANA: Key = Key(235);
    pub const ZENKAKU: Key = Key(236);
    pub const HANKAKU: Key = Key(237);
    pub const ZENKAKU_HANKAKU: Key = Key(238);
    pub const TOUROKU: Key = Key(239);
    pub const MASSYO: Key = Key(240);
    pub const KANA_LOCK: Key = Key(241);
    pub const KANA_SHIFT: Key = Key(242);
    pub const EISU_SHIFT: Key = Key(243);
    pub const EISU_TOGGLE: Key = Key(244);
    pub const HANGUL: Key = Key(245);
    pub const HANGUL_START: Key = Key(246);
    pub const HANGUL_END: Key = Key(247);
    pub const HANGUL_HANJA: Key = Key(248);
    pub const HANGUL_JAMO: Key = Key(249);
    pub const HANGUL_ROMAJA: Key = Key(250);
    pub const HANGUL_JEONJA: Key = Key(251);
    pub const HANGUL_BANJA: Key = Key(252);
    pub const HANGUL_PREHANJA: Key = Key(253);
    pub const HANGUL_POSTHANJA: Key = Key(254);
    pub const HANGUL_SPECIAL: Key = Key(255);
    pub const DEAD_GRAVE: Key = Key(256);
    pub const DEAD_ACUTE: Key = Key(257);
    pub const DEAD_CIRCUMFLEX: Key = Key(258);
    pub const DEAD_TILDE: Key = Key(259);
    pub const DEAD_MACRON: Key = Key(260);
    pub const DEAD_BREVE: Key = Key(261);
    pub const DEAD_ABOVEDOT: Key = Key(262);
    pub const DEAD_DIAERESIS: Key = Key(263);
    pub const DEAD_ABOVERING: Key = Key(264);
    pub const DEAD_DOUBLEACUTE: Key = Key(265);
    pub const DEAD_CARON: Key = Key(266);
    pub const DEAD_CEDILLA: Key = Key(267);
    pub const DEAD_OGONEK: Key = Key(268);
    pub const DEAD_IOTA: Key = Key(269);
    pub const DEAD_VOICED_SOUND: Key = Key(270);
    pub const DEAD_SEMIVOICED_SOUND: Key = Key(271);
    pub const DEAD_BELOWDOT: Key = Key(272);
    pub const DEAD_HOOK: Key = Key(273);
    pub const DEAD_HORN: Key = Key(274);
    pub const BACK: Key = Key(275);
    pub const FORWARD: Key = Key(276);
    pub const STOP: Key = Key(277);
    pub const REFRESH: Key = Key(278);
    pub const VOLUMEDOWN: Key = Key(279);
    pub const VOLUMEMUTE: Key = Key(280);
    pub const VOLUMEUP: Key = Key(281);
    pub const BASSBOOST: Key = Key(282);
    pub const BASSUP: Key = Key(283);
    pub const BASSDOWN: Key = Key(284);
    pub const TREBLEUP: Key = Key(285);
    pub const TREBLEDOWN: Key = Key(286);
    pub const MEDIAPLAY: Key = Key(287);
    pub const MEDIASTOP: Key = Key(288);
    pub const MEDIAPREVIOUS: Key = Key(289);
    pub const MEDIANEXT: Key = Key(290);
    pub const MEDIARECORD: Key = Key(291);
    pub const MEDIAPAUSE: Key = Key(292);
    pub const MEDIATOGGLEPLAYPAUSE: Key = Key(293);
    pub const HOMEPAGE: Key = Key(294);
    pub const FAVORITES: Key = Key(295);
    pub const SEARCH: Key = Key(296);
    pub const STANDBY: Key = Key(297);
    pub const OPENURL: Key = Key(298);
    pub const LAUNCHMAIL: Key = Key(299);
    pub const LAUNCHMEDIA: Key = Key(300);
    pub const LAUNCH0: Key = Key(301);
    pub const LAUNCH1: Key = Key(302);
    pub const LAUNCH2: Key = Key(303);
    pub const LAUNCH3: Key = Key(304);
    pub const LAUNCH4: Key = Key(305);
    pub const LAUNCH5: Key = Key(306);
    pub const LAUNCH6: Key = Key(307);
    pub const LAUNCH7: Key = Key(308);
    pub const LAUNCH8: Key = Key(309);
    pub const LAUNCH9: Key = Key(310);
    pub const LAUNCHA: Key = Key(311);
    pub const LAUNCHB: Key = Key(312);
    pub const LAUNCHC: Key = Key(313);
    pub const LAUNCHD: Key = Key(314);
    pub const LAUNCHE: Key = Key(315);
    pub const LAUNCHF: Key = Key(316);
    pub const LAUNCHG: Key = Key(317);
    pub const LAUNCHH: Key = Key(318);
    pub const MONBRIGHTNESSUP: Key = Key(319);
    pub const MONBRIGHTNESSDOWN: Key = Key(320);
    pub const KEYBOARDLIGHTONOFF: Key = Key(321);
    pub const KEYBOARDBRIGHTNESSUP: Key = Key(322);
    pub const KEYBOARDBRIGHTNESSDOWN: Key = Key(323);
    pub const POWEROFF: Key = Key(324);
    pub const WAKEUP: Key = Key(325);
    pub const EJECT: Key = Key(326);
    pub const SCREENSAVER: Key = Key(327);
    pub const WWW: Key = Key(328);
    pub const MEMO: Key = Key(329);
    pub const LIGHTBULB: Key = Key(330);
    pub const SHOP: Key = Key(331);
    pub const HISTORY: Key = Key(332);
    pub const ADDFAVORITE: Key = Key(333);
    pub const HOTLINKS: Key = Key(334);
    pub const BRIGHTNESSADJUST: Key = Key(335);
    pub const FINANCE: Key = Key(336);
    pub const COMMUNITY: Key = Key(337);
    pub const AUDIOREWIND: Key = Key(338);
    pub const BACKFORWARD: Key = Key(339);
    pub const APPLICATIONLEFT: Key = Key(340);
    pub const APPLICATIONRIGHT: Key = Key(341);
    pub const BOOK: Key = Key(342);
    pub const CD: Key = Key(343);
    pub const CALCULATOR: Key = Key(344);
    pub const TODOLIST: Key = Key(345);
    pub const CLEARGRAB: Key = Key(346);
    pub const CLOSE: Key = Key(347);
    pub const COPY: Key = Key(348);
    pub const CUT: Key = Key(349);
    pub const DISPLAY: Key = Key(350);
    pub const DOS: Key = Key(351);
    pub const DOCUMENTS: Key = Key(352);
    pub const EXCEL: Key = Key(353);
    pub const EXPLORER: Key = Key(354);
    pub const GAME: Key = Key(355);
    pub const GO: Key = Key(356);
    pub const ITOUCH: Key = Key(357);
    pub const LOGOFF: Key = Key(358);
    pub const MARKET: Key = Key(359);
    pub const MEETING: Key = Key(360);
    pub const MENUKB: Key = Key(361);
    pub const MENUPB: Key = Key(362);
    pub const MYSITES: Key = Key(363);
    pub const NEWS: Key = Key(364);
    pub const OFFICEHOME: Key = Key(365);
    pub const OPTION: Key = Key(366);
    pub const PASTE: Key = Key(367);
    pub const PHONE: Key = Key(368);
    pub const CALENDAR: Key = Key(369);
    pub const REPLY: Key = Key(370);
    pub const RELOAD: Key = Key(371);
    pub const ROTATEWINDOWS: Key = Key(372);
    pub const ROTATIONPB: Key = Key(373);
    pub const ROTATIONKB: Key = Key(374);
    pub const SAVE: Key = Key(375);
    pub const SEND: Key = Key(376);
    pub const SPELL: Key = Key(377);
    pub const SPLITSCREEN: Key = Key(378);
    pub const SUPPORT: Key = Key(379);
    pub const TASKPANE: Key = Key(380);
    pub const TERMINAL: Key = Key(381);
    pub const TOOLS: Key = Key(382);
    pub const TRAVEL: Key = Key(383);
    pub const VIDEO: Key = Key(384);
    pub const WORD: Key = Key(385);
    pub const XFER: Key = Key(386);
    pub const ZOOMIN: Key = Key(387);
    pub const ZOOMOUT: Key = Key(388);
    pub const AWAY: Key = Key(389);
    pub const MESSENGER: Key = Key(390);
    pub const WEBCAM: Key = Key(391);
    pub const MAILFORWARD: Key = Key(392);
    pub const PICTURES: Key = Key(393);
    pub const MUSIC: Key = Key(394);
    pub const BATTERY: Key = Key(395);
    pub const BLUETOOTH: Key = Key(396);
    pub const WLAN: Key = Key(397);
    pub const UWB: Key = Key(398);
    pub const AUDIOFORWARD: Key = Key(399);
    pub const AUDIOREPEAT: Key = Key(400);
    pub const AUDIORANDOMPLAY: Key = Key(401);
    pub const SUBTITLE: Key = Key(402);
    pub const AUDIOCYCLETRACK: Key = Key(403);
    pub const TIME: Key = Key(404);
    pub const HIBERNATE: Key = Key(405);
    pub const VIEW: Key = Key(406);
    pub const TOPMENU: Key = Key(407);
    pub const POWERDOWN: Key = Key(408);
    pub const SUSPEND: Key = Key(409);
    pub const CONTRASTADJUST: Key = Key(410);
    pub const MEDIALAST: Key = Key(411);
    pub const CALL: Key = Key(412);
    pub const CAMERA: Key = Key(413);
    pub const CAMERAFOCUS: Key = Key(414);
    pub const CONTEXT1: Key = Key(415);
    pub const CONTEXT2: Key = Key(416);
    pub const CONTEXT3: Key = Key(417);
    pub const CONTEXT4: Key = Key(418);
    pub const FLIP: Key = Key(419);
    pub const HANGUP: Key = Key(420);
    pub const NO: Key = Key(421);
    pub const SELECT: Key = Key(422);
    pub const YES: Key = Key(423);
    pub const TOGGLECALLHANGUP: Key = Key(424);
    pub const VOICEDIAL: Key = Key(425);
    pub const LASTNUMBERREDIAL: Key = Key(426);
    pub const EXECUTE: Key = Key(427);
    pub const PRINTER: Key = Key(428);
    pub const PLAY: Key = Key(429);
    pub const SLEEP: Key = Key(430);
    pub const ZOOM: Key = Key(431);
    pub const CANCEL: Key = Key(432);
    pub const MOUSE1: Key = Key(433);
    pub const MOUSE2: Key = Key(434);
    pub const MOUSE3: Key = Key(435);
    pub const MOUSE4: Key = Key(436);
    pub const MOUSE5: Key = Key(437);
    pub const MOUSE6: Key = Key(438);
    pub const MOUSE7: Key = Key(439);
    pub const MOUSE8: Key = Key(440);
    pub const MOUSE9: Key = Key(441);
    pub const MOUSE10: Key = Key(442);
    pub const MOUSE11: Key = Key(443);
    pub const MOUSE12: Key = Key(444);
    pub const MOUSE13: Key = Key(445);
    pub const MOUSE14: Key = Key(446);
    pub const MOUSE15: Key = Key(447);
    pub const MOUSE16: Key = Key(448);
    pub const MOUSE17: Key = Key(449);
    pub const MOUSE18: Key = Key(450);
    pub const MOUSE19: Key = Key(451);
    pub const MOUSE20: Key = Key(452);
    pub const MOUSE21: Key = Key(453);
    pub const MOUSE22: Key = Key(454);
    pub const MOUSE23: Key = Key(455);
    pub const MOUSE24: Key = Key(456);
    pub const MOUSE25: Key = Key(457);
    pub const MOUSE26: Key = Key(458);
    pub const MOUSE27: Key = Key(459);
    pub const MOUSE28: Key = Key(460);
    pub const MOUSE29: Key = Key(461);
    pub const BACKSLASH_RT102: Key = Key(462);
    pub const OPEN: Key = Key(463);
    pub const FIND: Key = Key(464);
    pub const REDO: Key = Key(465);
    pub const UNDO: Key = Key(466);
    pub const FRONT: Key = Key(467);
    pub const PROPS: Key = Key(468);
    pub const VK_CANCEL: Key = Key(469);
    pub const DIGIT_0x07: Key = Key(470);
    pub const DIGIT_0x0A: Key = Key(471);
    pub const DIGIT_0x0B: Key = Key(472);
    pub const DIGIT_0x0E: Key = Key(473);
    pub const DIGIT_0x0F: Key = Key(474);
    pub const DIGIT_0x16: Key = Key(475);
    pub const VK_JUNJA: Key = Key(476);
    pub const VK_FINAL: Key = Key(477);
    pub const DIGIT_0x1A: Key = Key(478);
    pub const VK_ACCEPT: Key = Key(479);
    pub const VK_MODECHANGE: Key = Key(480);
    pub const VK_SELECT: Key = Key(481);
    pub const VK_PRINT: Key = Key(482);
    pub const VK_EXECUTE: Key = Key(483);
    pub const VK_HELP: Key = Key(484);
    pub const DIGIT_0x30: Key = Key(485);
    pub const DIGIT_0x31: Key = Key(486);
    pub const DIGIT_0x32: Key = Key(487);
    pub const DIGIT_0x33: Key = Key(488);
    pub const DIGIT_0x34: Key = Key(489);
    pub const DIGIT_0x35: Key = Key(490);
    pub const DIGIT_0x36: Key = Key(491);
    pub const DIGIT_0x37: Key = Key(492);
    pub const DIGIT_0x38: Key = Key(493);
    pub const DIGIT_0x39: Key = Key(494);
    pub const DIGIT_0x3A: Key = Key(495);
    pub const DIGIT_0x3B: Key = Key(496);
    pub const DIGIT_0x3C: Key = Key(497);
    pub const DIGIT_0x3D: Key = Key(498);
    pub const DIGIT_0x3E: Key = Key(499);
    pub const DIGIT_0x3F: Key = Key(500);
    pub const DIGIT_0x40: Key = Key(501);
    pub const DIGIT_0x41: Key = Key(502);
    pub const DIGIT_0x42: Key = Key(503);
    pub const DIGIT_0x43: Key = Key(504);
    pub const DIGIT_0x44: Key = Key(505);
    pub const DIGIT_0x45: Key = Key(506);
    pub const DIGIT_0x46: Key = Key(507);
    pub const DIGIT_0x47: Key = Key(508);
    pub const DIGIT_0x48: Key = Key(509);
    pub const DIGIT_0x49: Key = Key(510);
    pub const DIGIT_0x4A: Key = Key(511);
    pub const DIGIT_0x4B: Key = Key(512);
    pub const DIGIT_0x4C: Key = Key(513);
    pub const DIGIT_0x4D: Key = Key(514);
    pub const DIGIT_0x4E: Key = Key(515);
    pub const DIGIT_0x4F: Key = Key(516);
    pub const DIGIT_0x50: Key = Key(517);
    pub const DIGIT_0x51: Key = Key(518);
    pub const DIGIT_0x52: Key = Key(519);
    pub const DIGIT_0x53: Key = Key(520);
    pub const DIGIT_0x54: Key = Key(521);
    pub const DIGIT_0x55: Key = Key(522);
    pub const DIGIT_0x56: Key = Key(523);
    pub const DIGIT_0x57: Key = Key(524);
    pub const DIGIT_0x58: Key = Key(525);
    pub const DIGIT_0x59: Key = Key(526);
    pub const DIGIT_0x5A: Key = Key(527);
    pub const VK_LWIN: Key = Key(528);
    pub const VK_RWIN: Key = Key(529);
    pub const VK_APPS: Key = Key(530);
    pub const DIGIT_0x5E: Key = Key(531);
    pub const VK_SLEEP: Key = Key(532);
    pub const VK_SEPARATOR: Key = Key(533);
    pub const DIGIT_0x88: Key = Key(534);
    pub const DIGIT_0x89: Key = Key(535);
    pub const DIGIT_0x8A: Key = Key(536);
    pub const DIGIT_0x8B: Key = Key(537);
    pub const DIGIT_0x8C: Key = Key(538);
    pub const DIGIT_0x8D: Key = Key(539);
    pub const DIGIT_0x8E: Key = Key(540);
    pub const DIGIT_0x8F: Key = Key(541);
    pub const VK_OEM_FJ_JISHO: Key = Key(542);
    pub const VK_OEM_FJ_LOYA: Key = Key(543);
    pub const VK_OEM_FJ_ROYA: Key = Key(544);
    pub const DIGIT_0x97: Key = Key(545);
    pub const DIGIT_0x98: Key = Key(546);
    pub const DIGIT_0x99: Key = Key(547);
    pub const DIGIT_0x9A: Key = Key(548);
    pub const DIGIT_0x9B: Key = Key(549);
    pub const DIGIT_0x9C: Key = Key(550);
    pub const DIGIT_0x9D: Key = Key(551);
    pub const DIGIT_0x9E: Key = Key(552);
    pub const DIGIT_0x9F: Key = Key(553);
    pub const VK_LSHIFT: Key = Key(554);
    pub const VK_RSHIFT: Key = Key(555);
    pub const VK_LCONTROL: Key = Key(556);
    pub const VK_RCONTROL: Key = Key(557);
    pub const VK_LMENU: Key = Key(558);
    pub const VK_RMENU: Key = Key(559);
    pub const VK_BROWSER_BACK: Key = Key(560);
    pub const VK_BROWSER_FORWARD: Key = Key(561);
    pub const VK_BROWSER_REFRESH: Key = Key(562);
    pub const VK_BROWSER_STOP: Key = Key(563);
    pub const VK_BROWSER_SEARCH: Key = Key(564);
    pub const VK_BROWSER_FAVORITES: Key = Key(565);
    pub const VK_BROWSER_HOME: Key = Key(566);
    pub const VK_VOLUME_MUTE: Key = Key(567);
    pub const VK_VOLUME_DOWN: Key = Key(568);
    pub const VK_VOLUME_UP: Key = Key(569);
    pub const VK_MEDIA_NEXT_TRACK: Key = Key(570);
    pub const VK_MEDIA_PREV_TRACK: Key = Key(571);
    pub const VK_MEDIA_STOP: Key = Key(572);
    pub const VK_MEDIA_PLAY_PAUSE: Key = Key(573);
    pub const VK_LAUNCH_MAIL: Key = Key(574);
    pub const VK_LAUNCH_MEDIA_SELECT: Key = Key(575);
    pub const VK_LAUNCH_APP1: Key = Key(576);
    pub const VK_LAUNCH_APP2: Key = Key(577);
    pub const DIGIT_0xB8: Key = Key(578);
    pub const DIGIT_0xB9: Key = Key(579);
    pub const DIGIT_0xC1: Key = Key(580);
    pub const DIGIT_0xC2: Key = Key(581);
    pub const DIGIT_0xC3: Key = Key(582);
    pub const DIGIT_0xC4: Key = Key(583);
    pub const DIGIT_0xC5: Key = Key(584);
    pub const DIGIT_0xC6: Key = Key(585);
    pub const DIGIT_0xC7: Key = Key(586);
    pub const DIGIT_0xC8: Key = Key(587);
    pub const DIGIT_0xC9: Key = Key(588);
    pub const DIGIT_0xCA: Key = Key(589);
    pub const DIGIT_0xCB: Key = Key(590);
    pub const DIGIT_0xCC: Key = Key(591);
    pub const DIGIT_0xCD: Key = Key(592);
    pub const DIGIT_0xCE: Key = Key(593);
    pub const DIGIT_0xCF: Key = Key(594);
    pub const DIGIT_0xD0: Key = Key(595);
    pub const DIGIT_0xD1: Key = Key(596);
    pub const DIGIT_0xD2: Key = Key(597);
    pub const DIGIT_0xD3: Key = Key(598);
    pub const DIGIT_0xD4: Key = Key(599);
    pub const DIGIT_0xD5: Key = Key(600);
    pub const DIGIT_0xD6: Key = Key(601);
    pub const DIGIT_0xD7: Key = Key(602);
    pub const DIGIT_0xD8: Key = Key(603);
    pub const DIGIT_0xD9: Key = Key(604);
    pub const DIGIT_0xDA: Key = Key(605);
    pub const VK_OEM_8: Key = Key(606);
    pub const DIGIT_0xE0: Key = Key(607);
    pub const VK_OEM_AX: Key = Key(608);
    pub const VK_ICO_HELP: Key = Key(609);
    pub const VK_ICO_00: Key = Key(610);
    pub const VK_PROCESSKEY: Key = Key(611);
    pub const VK_ICO_CLEAR: Key = Key(612);
    pub const VK_PACKET: Key = Key(613);
    pub const DIGIT_0xE8: Key = Key(614);
    pub const VK_OEM_RESET: Key = Key(615);
    pub const VK_OEM_JUMP: Key = Key(616);
    pub const VK_OEM_PA1: Key = Key(617);
    pub const VK_OEM_PA2: Key = Key(618);
    pub const VK_OEM_PA3: Key = Key(619);
    pub const VK_OEM_WSCTRL: Key = Key(620);
    pub const VK_OEM_CUSEL: Key = Key(621);
    pub const VK_OEM_ATTN: Key = Key(622);
    pub const VK_OEM_FINISH: Key = Key(623);
    pub const VK_OEM_COPY: Key = Key(624);
    pub const VK_OEM_AUTO: Key = Key(625);
    pub const VK_OEM_ENLW: Key = Key(626);
    pub const VK_ATTN: Key = Key(627);
    pub const VK_CRSEL: Key = Key(628);
    pub const VK_EXSEL: Key = Key(629);
    pub const VK_EREOF: Key = Key(630);
    pub const VK_PLAY: Key = Key(631);
    pub const VK_ZOOM: Key = Key(632);
    pub const VK_NONAME: Key = Key(633);
    pub const VK_PA1: Key = Key(634);
    pub const VK_OEM_CLEAR: Key = Key(635);
}

/// Code virtuel Windows de chaque touche (`get_virtual_key` d'`obs-windows.c`,
/// relevé sur le C compilé ; 0 si la touche n'en a pas).
pub(crate) static VIRTUAL_KEYS: [u16; 636] = [
    0, 13, 0, 27, 9, 245, 8, 45, 46, 19, 44, 0, 12, 36, 35, 37, 38, 39, 40, 33, 34, 16, 17, 0, 18, 0, 20, 144, 145,
    112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134,
    135, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 222, 0, 0, 0, 187, 188, 189, 190,
    191, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 0, 106, 107, 0, 109, 110, 111, 96, 97, 98, 99, 100, 101, 102, 103,
    104, 105, 0, 186, 0, 0, 0, 0, 0, 0, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84,
    85, 86, 87, 88, 89, 90, 219, 220, 221, 0, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 25, 29, 28, 0, 0, 0, 0, 0, 0, 0, 148, 147, 0, 0, 0, 0, 21, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 4, 5, 6, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 226, 0, 0, 0, 0, 0, 0, 3, 7, 10, 11, 14, 15,
    22, 23, 24, 26, 30, 31, 41, 42, 43, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66,
    67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95,
    108, 136, 137, 138, 139, 140, 141, 142, 143, 146, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161,
    162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184,
    185, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 213, 214,
    215, 216, 217, 218, 223, 224, 225, 227, 228, 229, 230, 231, 232, 233, 234, 235, 236, 237, 238, 239, 240, 241, 242,
    243, 244, 246, 247, 248, 249, 250, 251, 252, 253, 254,
];
