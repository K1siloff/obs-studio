//! État Lua des scripts (`load_lua_script` d'`obs-scripting-lua.c`) :
//! LuaJIT avec toutes ses bibliothèques, `ffi` comprise, et le chargement
//! des modules C (`package.cpath`), comme OBS.

pub use mlua;

/// `luaL_newstate` + `luaL_openlibs` + `luaopen_ffi`.
pub fn new_state() -> mlua::Lua {
    // SAFETY: `ffi` et les modules C sont ceux qu'OBS ouvre à ses
    // scripts ; le script en porte la responsabilité, comme dans OBS.
    unsafe { mlua::Lua::unsafe_new_with(mlua::StdLib::ALL, mlua::LuaOptions::default()) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn luajit_avec_ffi_et_bit() {
        let lua = super::new_state();
        let v: String = lua.load("return jit.version").eval().unwrap();
        assert!(v.starts_with("LuaJIT 2.1"), "{v}");
        let n: i64 = lua.load("local bit = require('bit'); return bit.band(0xff, 0x0f)").eval().unwrap();
        assert_eq!(n, 15);
        let n: i64 = lua.load("local ffi = require('ffi'); return ffi.sizeof('int32_t')").eval().unwrap();
        assert_eq!(n, 4);
    }
}
