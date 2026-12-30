//! Виды модулей и идентификаторы их свойств в отладчике платформы.

/// Имя файла модуля и его вид. `Module.bsl` носят общие модули и сервисы.
pub const BSL_FILE_MODULE_TYPE: &[(&str, &str)] = &[
    ("ObjectModule.bsl", "ObjectModule"),
    ("ManagerModule.bsl", "ManagerModule"),
    ("RecordSetModule.bsl", "RecordSetModule"),
    ("ValueManagerModule.bsl", "ValueManagerModule"),
    ("CommandModule.bsl", "CommandModule"),
    ("Module.bsl", "Module"),
    // Модуль внутри обычной формы, его вид уточняет путь.
    ("Form.bin", "Module"),
    ("ManagedApplicationModule.bsl", "ManagedApplicationModule"),
    ("SessionModule.bsl", "SessionModule"),
    ("ExternalConnectionModule.bsl", "ExternalConnectionModule"),
    ("OrdinaryApplicationModule.bsl", "OrdinaryApplicationModule"),
];

/// Вид модуля и его `property_id` (UUID из библиотек платформы).
pub const MODULE_TYPE_PROPERTY_ID: &[(&str, &str)] = &[
    ("ObjectModule", "a637f77f-3840-441d-a1c3-699c8c5cb7e0"),
    ("ManagerModule", "d1b64a2c-8078-4982-8190-8f81aefda192"),
    ("FormModule", "32e087ab-1491-49b6-aba7-43571b41ac2b"),
    ("RecordSetModule", "9f36fd70-4bf4-47f6-b235-935f73aab43f"),
    ("CommandModule", "078a6af8-d22c-4248-9c33-7e90075a3d2c"),
    ("ValueManagerModule", "3e58c91f-9aaa-4f42-8999-4baf33907b75"),
    ("Module", "d5963243-262e-4398-b4d7-fb16d06484f6"),
    (
        "ManagedApplicationModule",
        "d22e852a-cf8a-4f77-8ccb-3548e7792bea",
    ),
    ("SessionModule", "9b7bbbae-9771-46f2-9e4d-2489e0ffc702"),
    (
        "ExternalConnectionModule",
        "a4a9c1e2-1e54-4c7f-af06-4ca341198fac",
    ),
    (
        "OrdinaryApplicationModule",
        "a78d9ce3-4e0c-48d5-9863-ae7342eedf94",
    ),
];

fn find(table: &'static [(&'static str, &'static str)], name: &str) -> Option<&'static str> {
    for (key, value) in table {
        if *key == name {
            return Some(*value);
        }
    }
    None
}

pub fn module_type_by_filename(file_name: &str) -> Option<&'static str> {
    find(BSL_FILE_MODULE_TYPE, file_name)
}

pub fn property_id_by_type(module_type: &str) -> Option<&'static str> {
    find(MODULE_TYPE_PROPERTY_ID, module_type)
}
