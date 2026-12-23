use crate::locale::t;
/// Translate only the descriptor, not user/device supplied values or identifiers.
pub fn field(s: &str) -> String {
    if t("ru", "en") == "en" {
        return s.into();
    }
    for (en, ru) in [
        ("Maximum frequency (kHz)", "Максимальная частота (кГц)"),
        ("Base frequency (kHz)", "Базовая частота (кГц)"),
        ("Virtualization CPU flag", "Аппаратная виртуализация"),
        ("Frequency governor", "Регулятор частоты"),
        ("Frequency driver", "Драйвер частоты"),
        ("Physical cores", "Физические ядра"),
        ("Online CPUs", "Активные ядра"),
        ("Linux kernel", "Ядро Linux"),
        ("Operating system", "Операционная система"),
        ("System vendor", "Производитель"),
        ("Product", "Модель устройства"),
        ("Architecture", "Архитектура"),
        ("Available", "Доступно"),
        ("Total", "Всего"),
        ("Free", "Свободно"),
        ("Buffers", "Буферы"),
        ("Page cache", "Файловый кэш"),
        ("Reclaimable slab", "Освобождаемый slab"),
        ("Shared memory", "Разделяемая память"),
        ("Swap total", "Объём swap"),
        ("Swap free", "Свободно в swap"),
        ("Used memory", "Используется памяти"),
        ("Used swap", "Используется swap"),
        ("Swap in", "Чтение swap"),
        ("Swap out", "Запись swap"),
        ("NVIDIA driver", "Драйвер NVIDIA"),
        ("Model", "Модель"),
        ("Present", "Поддерживается"),
        ("Not exposed", "Не предоставляется"),
        ("CPU frequency", "Частота ЦП"),
        ("System uptime", "Время работы системы"),
        ("Memory pressure", "Давление памяти"),
    ] {
        if en == s {
            return ru.to_owned();
        }
    }
    for (en, ru) in [
        (" total receive", " · получено"),
        (" total send", " · отправлено"),
        (" receive", " · приём"),
        (" send", " · передача"),
        (" link", " · скорость соединения"),
        (" state", " · состояние"),
        (" read", " · чтение"),
        (" write", " · запись"),
        (" model", " · модель"),
        (" capacity", " · ёмкость"),
        (" Temperature", " · температура"),
        (" Fan", " · вентилятор"),
        (" Power", " · мощность"),
        (" Video decode", " · декодирование видео"),
        (" Video encode", " · кодирование видео"),
        (" Graphics clock", " · частота ядра"),
        (" Memory clock", " · частота памяти"),
        (" TX errors", " · ошибки передачи"),
        (" RX errors", " · ошибки приёма"),
    ] {
        if let Some(p) = s.strip_suffix(en) {
            return format!("{p}{ru}");
        }
    }
    s.into()
}
