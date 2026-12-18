# Захват курсора и вывод шлейфа

Перед вызовом [GetCursorInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getcursorinfo) запишите размер структуры в `cbSize`.
[GetIconInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-geticoninfo) создаёт растровые изображения. Освободите каждое через `DeleteObject` после использования.
У монохромного курсора [ICONINFO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-iconinfo) содержит обе маски в `hbmMask`. Разделите высоту маски пополам.

[DrawIconEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-drawiconex) с флагом `DI_NORMAL` учитывает альфа-канал или применяет маски AND и XOR.
После рисования вызовите [GdiFlush перед доступом к пикселям DIB](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-createdibsection).
Для инверсии XOR результат зависит от фона. Один полупрозрачный пиксель не воспроизведёт её на любом фоне.

[UpdateLayeredWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow) обновляет всё окно. Ограничьте его областью шлейфа.
Для [AC_SRC_ALPHA](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-blendfunction) используйте 32 бита на пиксель. Умножьте каждый цветовой канал на альфа-канал и разделите на 255.
Установите `SourceConstantAlpha` в 255, чтобы сохранить прозрачность каждого пикселя.
