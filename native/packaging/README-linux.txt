SWTOR Gear Calculator — Linux x86_64

Запуск

Распакуйте архив в домашнюю папку. Из каталога загрузок выполните команды ниже.

  mkdir -p "$HOME/Applications"
  tar -xzf swtor-calculator-@VERSION@-linux-x64.tar.gz -C "$HOME/Applications"
  "$HOME/Applications/swtor-calculator/swtor-calculator"

Сборка рассчитана на Ubuntu 22.04 и совместимые системы x86_64 с графическим
сеансом. Приложение использует системные SQLite, Fontconfig и XKB. При запуске
через X11 нужны также библиотеки X11/XCB.

Alfe

Скопируйте env.example под именем .env в ту же папку, где лежит исполняемый
файл. Откройте копию в текстовом редакторе и впишите свой ключ DeepSeek после
AI_API_KEY=. Если AI_API_KEY уже задана в окружении, Alfe возьмёт ключ оттуда.

Сохранения и обновления

Билды и чаты хранятся в ~/.local/share/swtor-calculator/builds.sqlite3.
Если вы задали абсолютный путь в XDG_DATA_HOME, база находится в
$XDG_DATA_HOME/swtor-calculator/builds.sqlite3.

Чтобы обновить программу, закройте её и распакуйте архив следующего выпуска
в прежний каталог. Ваш .env, билды и чаты сохранятся.
