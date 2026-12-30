//! Прерывание: после SIGINT или SIGTERM работа заканчивается отказом и обычным откатом.

/// Ошибка, если программу просят завершиться. Проверяется между файлами и шагами.
pub fn check() -> Result<(), String> {
    match ci_signal::caught() {
        Some(2) => Err("прервано сигналом SIGINT".to_string()),
        Some(_) => Err("прервано сигналом SIGTERM".to_string()),
        None => Ok(()),
    }
}
