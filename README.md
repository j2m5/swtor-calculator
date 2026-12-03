# SWTOR Gear Calculator

## Нативный калькулятор на Rust

Первый экран на Rust и Slint открывается в фиксированном окне 1500 × 745. В магазине есть 176 предметов, в сумке 108 ячеек. Правый клик покупает вещь, надевает её из сумки или снимает с персонажа. Вещи можно перетаскивать в свободные ячейки. Наведение показывает характеристики, а клик по иконке бонуса пересчитывает статы.

Для сборки из корня репозитория понадобится Rust stable и системный компоновщик. На Linux нужны также `pkg-config` и файлы разработки Fontconfig. Каталог, иконки и шрифт включены в исполняемый файл.

```sh
cargo run --locked --release --manifest-path native/Cargo.toml
cargo test --locked --release --workspace --manifest-path native/Cargo.toml
```

На Windows готовое приложение находится в `native/target/release/swtor-calculator.exe`. Эта версия хранит персонажа до закрытия окна. Редактор модификаций, сохранение и импорт билдов, диаграммы, пилоны и чат Alfe входят в следующие этапы переноса. [План переноса](docs/superpowers/specs/2026-12-03-rust-desktop-design.md)

Сценарии для Windows запускаются из корня репозитория после релизной сборки. Первый управляет мышью в окне приложения. Второй выполняет три пары запусков и сохраняет результаты в `native/target/windows-measurements.json`.

```powershell
powershell -NoProfile -File native/tools/measure-windows.ps1 -MouseSmoke
powershell -NoProfile -File native/tools/measure-windows.ps1
```

Чтобы измерить память при открытом окне, добавьте `-Visible -OutputPath native/target/windows-memory-visible.json` ко второй команде. [Сравнение с Electron и условия замера](docs/superpowers/plans/2026-12-03-rust-first-screen.md#результат-на-windows-x64-3-декабря-2026-года)

Курсоры и выравнивание кредитов можно проверить в реальном окне при разных масштабах Windows.

```powershell
powershell -NoProfile -File native/tools/visual-smoke-windows.ps1 -ScaleFactor 1.5
```

## Версия на Electron и Vue

### Project setup
```
npm install
```

### Compiles and hot-reloads for development
```
npm run serve
```

### Compiles and minifies for production
```
npm run build
```

### Run the calculator regression tests in Electron
```
npm test
```

The tests use an isolated profile and a simulated Gemini response.

### Customize configuration
See [Configuration Reference](https://cli.vuejs.org/config/).
