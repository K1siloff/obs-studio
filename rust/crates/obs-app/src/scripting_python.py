# Prélude Python du moteur Rust d'OBS : crée le module `obspython`.
#
# Chaque fonction d'`obspython` transmet ses arguments à la fonction
# d'`obslua` de même nom, dans l'état Lua caché du script en cours
# (`_obsrs.call`) ; les objets d'OBS reviennent comme des poignées
# opaques, les fonctions Python passées en rappel sont gardées ici et
# rappelées par `_obsrs.entry`.

import sys
import json
import types
import importlib
import traceback
import _obsrs

_funcs = {}
_pending = []
_mods = {}
_paths = []


class _H(object):
    """Objet d'OBS (pointeur SWIG) : ses champs passent par Lua."""

    __slots__ = ("_i", "_t")

    def __init__(self, i, t):
        object.__setattr__(self, "_i", i)
        object.__setattr__(self, "_t", t)

    def __del__(self):
        try:
            _pending.append(self._i)
        except Exception:
            pass

    def __getattr__(self, k):
        if k.startswith("__"):
            raise AttributeError(k)
        return _call({"op": "get", "h": self._i, "k": k}, AttributeError)

    def __setattr__(self, k, v):
        _call({"op": "set", "h": self._i, "k": k, "v": _enc(v)}, AttributeError)

    def __eq__(self, o):
        if not isinstance(o, _H):
            return NotImplemented
        return _call({"op": "eq", "a": self._i, "b": o._i})

    def __ne__(self, o):
        r = self.__eq__(o)
        return r if r is NotImplemented else not r

    def __hash__(self):
        return hash(self._t)

    def __repr__(self):
        return "<Swig Object of type '%s' at %s>" % (self._t, _call({"op": "str", "h": self._i}))

    def __call__(self, *a):
        return _call({"op": "callh", "h": self._i, "args": [_enc(x) for x in a]}, TypeError)


def _enc(v):
    if v is None or v is True or v is False or isinstance(v, str):
        return v
    if isinstance(v, int):
        return v
    if isinstance(v, float):
        if v != v:
            return {"x": "nan"}
        if v == float("inf"):
            return {"x": "inf"}
        if v == float("-inf"):
            return {"x": "-inf"}
        return v
    if isinstance(v, _H):
        return {"h": v._i}
    if isinstance(v, (list, tuple)):
        return [_enc(x) for x in v]
    if isinstance(v, dict):
        return {"d": [[_enc(k), _enc(x)] for k, x in v.items()]}
    if isinstance(v, (bytes, bytearray)):
        return {"b": bytes(v).hex()}
    if callable(v):
        _funcs[id(v)] = v
        return {"f": id(v)}
    raise TypeError("type not supported by obspython: " + type(v).__name__)


def _dec(v):
    if isinstance(v, list):
        return [_dec(x) for x in v]
    if isinstance(v, dict):
        if "h" in v:
            return _H(v["h"], v.get("t", ""))
        if "d" in v:
            return {_dec(k): _dec(x) for k, x in v["d"]}
        if "x" in v:
            return float(v["x"])
        if "b" in v:
            return bytes.fromhex(v["b"])
        if "t" in v:
            return tuple(_dec(x) for x in v["t"])
    return v


def _call(req, exc=RuntimeError):
    if _pending:
        req["rel"] = _pending[:]
        del _pending[:]
    r = json.loads(_obsrs.call(json.dumps(req)))
    if "err" in r:
        raise exc(r["err"])
    return _dec(r.get("v"))


def _fn(name):
    def f(*args):
        return _call({"op": "fn", "n": name, "args": [_enc(a) for a in args]}, TypeError)

    f.__name__ = name
    f.__qualname__ = name
    return f


def _log(endl):
    # `py_script_log_internal` : morceaux gardés jusqu'au saut de ligne.
    def f(log_level, msg):
        if not isinstance(log_level, int) or not isinstance(msg, str):
            raise TypeError("script_log expects (int, str)")
        _call({"op": "log", "l": log_level, "m": msg, "e": endl})

    return f


def _no_c_callback(name):
    def f(*args):
        raise TypeError("in method '%s', a C callback is required" % name)

    f.__name__ = name
    return f


def _make():
    m = types.ModuleType("obspython")
    info = _call({"op": "names"})
    for name in info["fns"]:
        m.__dict__[name] = _fn(name)
    for name, v in info["consts"].items():
        m.__dict__[name] = v
    # Fonctions propres à `obspython` (`add_hook_functions`) ; Python
    # n'inscrit pas de types de sources.
    m.script_log_no_endl = _log(False)
    m.script_log = _log(True)
    m.obs_source_enum_filters = _no_c_callback("obs_source_enum_filters")
    m.__dict__.pop("obs_register_source", None)
    return m


obspython = _make()
sys.modules["obspython"] = obspython


def _load(req):
    uid, name, d = req["uid"], req["name"], req["dir"]
    # `add_to_python_path`
    if d and d not in _paths:
        sys.path.append(d)
        _paths.append(d)
    m = _mods.get(uid)
    try:
        if m is None:
            m = importlib.import_module(name)
        else:
            m = importlib.reload(m)
    except BaseException:
        traceback.print_exc()
        return {"ok": False}
    m.obspython = obspython
    m.__script_dir__ = d

    def script_path():
        return m.__dict__.get("__script_dir__")

    m.script_path = script_path
    _mods[uid] = m
    out = {}
    for k in (
        "script_properties",
        "script_update",
        "script_save",
        "script_defaults",
        "script_description",
        "script_tick",
        "script_load",
        "script_unload",
    ):
        f = getattr(m, k, None)
        if f is not None:
            out[k] = _enc(f)["f"] if callable(f) else None
    return {"ok": True, "f": out}


def entry(s):
    req = json.loads(s)
    op = req["op"]
    try:
        if op == "call":
            f = _funcs.get(req["f"])
            if f is None:
                return '{"v": null}'
            r = f(*[_dec(a) for a in req["args"]])
            return json.dumps({"v": _enc(r)})
        if op == "load":
            return json.dumps(_load(req))
        if op == "drop":
            for fid in req["fids"]:
                _funcs.pop(fid, None)
            return "{}"
        if op == "forget":
            _mods.pop(req["uid"], None)
            return "{}"
    except BaseException:
        traceback.print_exc()
    return '{"v": null}'


_obsrs.entry = entry
