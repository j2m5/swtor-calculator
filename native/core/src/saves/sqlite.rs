//! Small RAII binding to the operating system SQLite. All application data uses
//! bound parameters; connections and statements never escape this module.
use super::Result;
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    ptr,
};

#[cfg_attr(target_os = "windows", link(name = "winsqlite3"))]
#[cfg_attr(not(target_os = "windows"), link(name = "sqlite3"))]
extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
    fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        size: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        index: c_int,
        value: *const c_char,
        len: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_count(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, column: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut c_void, column: c_int) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
}

pub(super) struct Connection(*mut c_void);
struct Statement(*mut c_void);
impl Drop for Connection {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}
impl Connection {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let path = path
            .to_str()
            .ok_or("Путь к базе данных содержит недопустимые символы Unicode")?;
        let path = CString::new(path).map_err(|_| "Путь к базе данных содержит нулевой символ")?;
        let mut handle = ptr::null_mut();
        // READWRITE | CREATE | FULLMUTEX. The connection is not Send/Sync.
        let rc =
            unsafe { sqlite3_open_v2(path.as_ptr(), &mut handle, 2 | 4 | 0x10000, ptr::null()) };
        if handle.is_null() {
            return Err("Не удалось создать подключение к хранилищу SQLite".into());
        }
        let db = Self(handle);
        if rc != 0 {
            return Err(db.error());
        }
        if unsafe { sqlite3_busy_timeout(db.0, 5000) } != 0 {
            return Err(db.error());
        }
        Ok(db)
    }
    fn error(&self) -> String {
        // SQLite owns this nul-terminated message for the connection lifetime.
        let detail = unsafe {
            CStr::from_ptr(sqlite3_errmsg(self.0))
                .to_string_lossy()
                .into_owned()
        };
        format!("Ошибка хранилища SQLite: {detail}")
    }
    pub fn query(&self, sql: &str, params: &[&str]) -> Result<Vec<Vec<String>>> {
        let sql = CString::new(sql).map_err(|_| "Запрос SQLite содержит нулевой символ")?;
        let mut handle = ptr::null_mut();
        let rc =
            unsafe { sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut handle, ptr::null_mut()) };
        let statement = Statement(handle);
        if rc != 0 {
            return Err(self.error());
        }
        for (index, param) in params.iter().enumerate() {
            let len = c_int::try_from(param.len())
                .map_err(|_| "Данные превышают допустимый размер параметра SQLite")?;
            // SQLITE_STATIC: the borrowed input strings outlive statement's finalization.
            if unsafe {
                sqlite3_bind_text(
                    statement.0,
                    (index + 1) as c_int,
                    param.as_ptr().cast(),
                    len,
                    None,
                )
            } != 0
            {
                return Err(self.error());
            }
        }
        let mut rows = Vec::new();
        loop {
            match unsafe { sqlite3_step(statement.0) } {
                100 => {
                    let mut row = Vec::new();
                    for column in 0..unsafe { sqlite3_column_count(statement.0) } {
                        let pointer = unsafe { sqlite3_column_text(statement.0, column) };
                        let len = unsafe { sqlite3_column_bytes(statement.0, column) } as usize;
                        let bytes = if pointer.is_null() {
                            &[][..]
                        } else {
                            unsafe { std::slice::from_raw_parts(pointer, len) }
                        };
                        row.push(
                            std::str::from_utf8(bytes)
                                .map_err(|_| {
                                    "Текст хранилища SQLite имеет некорректную кодировку UTF-8"
                                })?
                                .to_owned(),
                        );
                    }
                    rows.push(row);
                }
                101 => return Ok(rows),
                _ => return Err(self.error()),
            }
        }
    }
    pub fn transaction<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        self.query("BEGIN IMMEDIATE", &[])?;
        struct Rollback<'a>(&'a Connection, bool);
        impl Drop for Rollback<'_> {
            fn drop(&mut self) {
                if self.1 {
                    let _ = self.0.query("ROLLBACK", &[]);
                }
            }
        }
        let mut guard = Rollback(self, true);
        let value = action()?;
        self.query("COMMIT", &[])?;
        guard.1 = false;
        Ok(value)
    }
}
