// SPDX-License-Identifier: AGPL-3.0-or-later
// Pomoc (F1): tematy i opisy ustawień. Składnia tekstu: akapity rozdzielone pustą linią,
// linie „- ” to lista, **pogrubienie**, `kod`, [[klucz_ustawienia]] i [[#temat]] to odnośniki,
// akapit [[img:nazwa]] to ilustracja z help-images.ts.

import { figure } from "./help-images";

export const CATEGORY: Record<string, string> = {
  "printer.general": "Ogólne",
  "printer.extruder": "Ekstruder",
  "printer.limits": "Limity maszyny",
  "printer.gcode": "G-code",
  "filament.basic": "Podstawowe",
  "filament.temperature": "Temperatury",
  "filament.cooling": "Chłodzenie",
  "filament.gcode": "G-code",
  "process.quality": "Jakość",
  "process.walls": "Ściany i powłoki",
  "process.infill": "Wypełnienie",
  "process.speed": "Prędkości",
  "process.acceleration": "Przyspieszenia",
  "process.support": "Podpory",
  "process.adhesion": "Przyczepność",
  "process.advanced": "Zaawansowane",
  "process.multimaterial": "Wiele filamentów",
};

export interface HelpTopic {
  id: string;
  title: string;
  body: string;
}

export const TOPICS: HelpTopic[] = [
  {
    id: "start",
    title: "Pierwsze kroki",
    body: `Praca z programem przebiega w trzech zakładkach u góry okna: **Przygotuj**, **Podgląd** i **Urządzenie**.

- **Przygotuj** – dodaj modele (przycisk „Dodaj model…”, Ctrl+O albo przeciągnij pliki STL/OBJ/3MF na okno), ustaw je na stole, wybierz drukarkę, filament i proces po lewej stronie.
- **Tnij płytę** (Ctrl+R) – program dzieli modele na warstwy i generuje G-code. Po cięciu przechodzi do podglądu.
- **Podgląd** – warstwy i ścieżki z kolorami według typu, prędkości albo szerokości linii; suwak warstw i ruchu dyszy, czas i filament.
- **Zapisz** (Ctrl+S) zapisuje projekt 3MF: modele z położeniem, wybrane presety i niezapisane zmiany ustawień. Plik otwierają też PrusaSlicer, Orca i Bambu Studio (sama geometria). Kropka przy „Zapisz” i w tytule okna oznacza niezapisane zmiany.
- **Eksportuj G-code…** zapisuje plik, a **Wyślij do drukarki…** wysyła go przez sieć (patrz [[#device]]).

Ustawienia są warstwowe: wartości domyślne → preset drukarki → filament → proces → Twoje niezapisane zmiany. Przy każdej wartości widać, skąd pochodzi (patrz [[#settings]]).`,
  },
  {
    id: "keys",
    title: "Skróty klawiszowe",
    body: `- **F1** – pomoc; gdy kursor stoi w polu ustawienia, otwiera jego opis.
- **Ctrl+O** – dodaj model.
- **Ctrl+S** – zapisz projekt (3MF), **Ctrl+Shift+S** – zapisz jako, **Ctrl+Shift+O** – otwórz projekt.
- **Ctrl+R** – tnij płytę.
- **W / E / S / F** – przesuwanie, obrót, skala, „połóż płasko” (zakładka Przygotuj).
- **A** – rozmieść obiekty na stole.
- **Ctrl+A** – zaznacz wszystko, **Esc** – odznacz.
- **Ctrl+D** – powiel zaznaczone, **Delete** – usuń zaznaczone.
- W podglądzie: **↑ / ↓** zmieniają warstwę, **← / →** przesuwają dyszę wzdłuż ścieżek.
- Kamera drukarki: dwuklik lub ⛶ – powiększenie, **Esc** – zamknięcie.`,
  },
  {
    id: "settings",
    title: "Ustawienia, presety i formuły",
    body: `Każde ustawienie należy do jednego typu presetu: **drukarka** (maszyna i G-code), **filament** (materiał, temperatury, chłodzenie) albo **proces** (jakość, ściany, wypełnienie, prędkości, podpory).

Etykieta po prawej stronie wartości mówi, skąd ona pochodzi: *domyślne*, *drukarka*, *filament*, *proces* albo *niezapisane* (zmienione przez Ciebie). Przycisk ↺ przywraca wartość z presetu.

**Formuły.** Wartość zaczynająca się od \`=\` jest wyliczana z innych ustawień, np. \`=line_width\` albo \`=nozzle_diameter * 1.125\`. Takie pola mają znak ƒ. Wpisanie zwykłej liczby zastępuje formułę.

**Poziomy.** Lista „Proste / Zaawansowane / Eksperckie” ukrywa rzadziej używane opcje. Wyszukiwarka zawsze przeszukuje wszystkie.

Znak **?** przy nazwie ustawienia otwiera jego opis w tym oknie.`,
  },
  {
    id: "supports",
    title: "Podpory",
    body: `Włącz [[enable_support]] i wybierz [[support_type]]:

- **normal** – klasyczne podpory pionowe pod nawisami: gęsty interfejs bezpośrednio pod modelem i rzadsza podstawa.
- **tree** – podpory drzewiaste: gałęzie zbiegają się w pnie, omijają model i zużywają mniej materiału. Interfejs powstaje tylko pod szerokimi nawisami; łagodne zbocza dostają same czubki gałęzi.

[[img:support_types]]

[[img:overhang]]

[[img:support_gap]]

Najważniejsze parametry: [[support_threshold_angle]] (od jakiego kąta nawis wymaga podpory), [[support_top_z_distance]] (szczelina, dzięki której podporę da się oderwać), [[support_object_xy_distance]] i [[support_on_build_plate_only]].`,
  },
  {
    id: "modifiers",
    title: "Modyfikatory i zakresy wysokości",
    body: `Każdy obiekt może mieć **własne ustawienia**, inne niż reszta płyty. Zaznacz obiekt – w prawym dolnym rogu widoku pojawi się panel **Modyfikatory obiektu**.

- **Ustawienia obiektu** – np. 4 obwody i 40% wypełnienia tylko dla tej części, a reszta płyty zostaje bez zmian. Dostępne są ustawienia jakości, ścian i wypełnienia ([[wall_loops]], [[sparse_infill_density]], [[sparse_infill_pattern]], [[top_shell_layers]], szerokości linii, [[ironing_type]]…).
- **Zakresy wysokości** – ustawienia tylko od jednej do drugiej wysokości obiektu (w mm od stołu), np. gęstsze wypełnienie pod gwintem albo cieńsze warstwy ([[layer_height]]) na zaokrąglonej górze. Warstwy są wspólne dla całej płyty, więc wysokość warstwy z zakresu obowiązuje na tej wysokości dla wszystkich obiektów.

Obiekt z modyfikatorami ma na liście znak ⚙. Modyfikatory zapisują się w projekcie (Ctrl+S). Ustawienia dotyczące całego wydruku – pierwsza warstwa, podpory, skirt, szew, prędkości, temperatury – są zawsze wspólne.

Jeśli obiekty z różnymi ustawieniami nachodzą na siebie, wspólna część zostanie wydrukowana dwa razy – program o tym ostrzeże.`,
  },
  {
    id: "import",
    title: "Import profili z OrcaSlicera i PrusaSlicera",
    body: `Przycisk **⇩** w karcie *Drukarka* otwiera import presetów z OrcaSlicera i PrusaSlicera. Program sam znajduje zainstalowane programy: profile producentów (ponad tysiąc drukarek w każdym) i Twoje własne presety. Przy każdej drukarce widać, z którego programu pochodzi.

- **Drukarki** – zaznacz swoją drukarkę (Twoje własne drukarki są zaznaczone na start i pogrubione). Razem z nią przychodzą pasujące do niej filamenty i procesy producenta, a z Orca także filamenty, które masz w niej włączone.
- **Twoje filamenty i procesy** – presety utworzone przez Ciebie, np. „PLA Hyper”. Domyślnie importowane są wszystkie; odznacz te, których nie chcesz.
- **Z pliku…** – presety wyeksportowane z Orca (\`.json\`, \`.orca_printer\`, \`.orca_filament\`) albo z PrusaSlicera (\`.ini\`: pojedynczy preset, paczka konfiguracji z *Eksportuj paczkę konfiguracji* albo pełna konfiguracja z *Eksportuj konfigurację*). Zawarte w nich drukarki pojawiają się na liście, a filamenty i procesy wśród Twoich presetów.
- **Wskaż folder…** – inna kopia programu, np. wersja przenośna, katalog danych albo katalog z profilami producentów.

Zaimportowane presety są na listach w osobnej grupie **Importowane** (Twoje presety zapisane w tym programie są w grupie **Własne**). Ustawienia bez odpowiednika w tym programie są pomijane, a brakujące biorą się z presetów ogólnych. G-code startowy i końcowy jest przenoszony razem z blokami \`{if}…{endif}\`, wyrażeniami \`warunek ? a : b\`, wzorcami \`=~ /…/\` i zmiennymi PrusaSlicera i Orca. Ponowny import tej samej drukarki aktualizuje jej presety.`,
  },
  {
    id: "calibration",
    title: "Kalibracje",
    body: `Przycisk **Kalibracja…** na górnym pasku dodaje na płytę gotowy model testowy. Zmieniana wartość jest ustawiona w zakresach wysokości obiektu (albo w ustawieniach poszczególnych obiektów), więc widać ją i można ją poprawić w ustawieniach obiektu. Domyślny zakres bierze się z bieżących ustawień filamentu.

- **Wieża temperatur** – sekcje po 10 mm, najgoręcej na dole, każda z nawisem 45°; rowki oznaczają granice sekcji ([[nozzle_temperature]]).
- **Przepływ** – osobne płytki 20 × 20 mm, każda z innym współczynnikiem przepływu; ocenia się górną powierzchnię ([[filament_flow_ratio]]).
- **Pressure advance** – pusta wieża 40 × 40 mm, PA rośnie co 2 mm; ocenia się narożniki ([[pressure_advance]]). Polecenie zależy od oprogramowania drukarki: \`SET_PRESSURE_ADVANCE\` (Klipper), \`M900 K\` (Marlin), \`M572\` (RepRapFirmware, Prusa).
- **Retrakcja** – dwa słupki na wspólnej podstawie, długość retrakcji rośnie co 5 mm; ocenia się nitki między słupkami ([[retraction_length]]).

Po wydruku wybierz najlepszą sekcję w pasku kalibracji (pod górnym paskiem) i kliknij **Zastosuj** – wartość trafi do bieżących ustawień; zapisz preset filamentu (albo drukarki – retrakcja), żeby ją zachować. Kolejność: najpierw temperatura, potem przepływ, pressure advance i retrakcja.

Te same zakresy działają też we własnych modelach: temperatura, pressure advance, długość i prędkość retrakcji oraz przepływ ustawione w zakresie wysokości albo w ustawieniach obiektu zmieniają G-code od tej wysokości.`,
  },
  {
    id: "travel",
    title: "Przejazdy",
    body: `Przejazd to ruch dyszy bez wytłaczania. Przy każdym przejeździe nad pustym miejscem filament jest cofany (retrakcja, [[retraction_length]]) i dysza podnosi się ([[z_hop]]), żeby nie ciągnąć nitek i nie zahaczać o wydruk – to kosztuje czas.

- [[reduce_infill_retraction]] – przejazdy, które nie wychodzą poza model, są bez retrakcji. Na typowym wydruku znika większość retrakcji (np. z prawie 2000 do ok. 150 na kopule, z ponad 19 tys. do ok. 130 przy wypełnieniu lightning).
- [[reduce_crossing_wall]] – przejazd, który przeciąłby ścianę zewnętrzną, objeżdża ją wewnątrz modelu.

Obszar dozwolony dla przejazdów kończy się na osi obwodu zewnętrznego, więc dysza nigdy nie przesuwa się nad zewnętrzną powierzchnią modelu. Przejazdy do innych obiektów i do podpór zawsze mają retrakcję.`,
  },
  {
    id: "thin",
    title: "Cienkie ściany i szczeliny (linie o zmiennej szerokości)",
    body: `Zwykłe obwody mają stałą szerokość, więc w miejscach, gdzie model nie jest wielokrotnością szerokości linii, coś musi zostać: za wąski fragment znika, a między obwodami zostaje szczelina.

[[img:thin]]

- **Cienkie ściany** ([[detect_thin_wall]]) – fragment węższy niż linia obwodu (czubek gwiazdy, cienkie żebro, kreska litery) jest drukowany linią prowadzoną jego środkiem; szerokość linii zmienia się wraz z grubością fragmentu.
- **Wypełnianie szczelin** ([[gap_fill]]) – szczelina między obwodami albo w ostrym narożniku dostaje linię o szerokości tej szczeliny (w podglądzie biała, typ „Wypełnienie szczelin”).

Środek i szerokość wąskich obszarów program wyznacza z ich osi środkowej (triangulacja brzegu). Linia o zmiennej szerokości jest dzielona na krótkie odcinki o stałej szerokości, drukowane jeden za drugim bez przejazdów. W podglądzie pokolorowanym wg szerokości linii widać, jak szerokość płynnie się zmienia.`,
  },
  {
    id: "brick",
    title: "Warstwy cegiełkowe",
    body: `Przy zwykłym cięciu wszystkie obwody (ściany) mają tę samą szerokość na każdej warstwie, więc styki między sąsiednimi obwodami leżą dokładnie jeden nad drugim. Tworzą one w ścianie pionową płaszczyznę osłabienia: wydruk łatwiej rozwarstwia się wzdłuż niej.

[[img:brick]]

Opcja [[brick_layers]] robi z obwodów „mur z cegieł”: na co drugiej warstwie drukowany jest **o jeden obwód mniej**, za to szerszy. Np. 3 × 0,45 mm przechodzi na przemian w 2 × ~0,65 mm. Szerokość jest dobrana tak, żeby zewnętrzna powierzchnia i granica wypełnienia zostały na swoim miejscu. Styki obwodów wypadają wtedy naprzemiennie, jak spoiny w murze.

- Działa od 2 obwodów ([[wall_loops]]); najlepsze efekty daje przy 3 i więcej.
- Pierwsza warstwa pozostaje zwykła.
- W bardzo wąskich miejscach, gdzie szersze obwody się nie mieszczą, używane są zwykłe.
- Szersza linia wymaga większego przepływu: sprawdź [[filament_max_volumetric_speed]].`,
  },
  {
    id: "metadata",
    title: "Miniatury i metadane G-code",
    body: `Na początku pliku G-code program zapisuje metadane w formacie zgodnym z PrusaSlicerem. Dzięki temu Klipper (Moonraker, Mainsail, Fluidd, KlipperScreen), OctoPrint i drukarki Prusa pokazują:

- miniaturę modelu – rozmiary i formaty z [[thumbnails]], np. \`96x96/PNG, 300x300/PNG\` (Creality/Klipper) albo \`16x16/QOI, 313x173/QOI, 440x240/QOI, 480x240/QOI, 300x300/PNG\` (Prusa MK4/Core One); obsługiwane są PNG i QOI;
- szacowany czas, zużycie filamentu (mm i g), typ i nazwę filamentu, wysokość warstwy i pierwszej warstwy, temperatury pierwszej warstwy, średnicę dyszy i wysokość obiektu;
- liczbę warstw: w odmianie **klipper** dodawane są polecenia \`SET_PRINT_STATS_INFO TOTAL_LAYER\` / \`CURRENT_LAYER\`, więc Mainsail i Fluidd pokazują „warstwa X z Y”.

[[img:kamp]]

**Etykiety obiektów** ([[label_objects]]) – każdy obiekt płyty dostaje nazwę i obrys:

- **Klipper**: \`EXCLUDE_OBJECT_DEFINE\` (przed G-code startowym) oraz \`EXCLUDE_OBJECT_START/END\` wokół ścieżek obiektu. Pozwala anulować pojedynczy obiekt w trakcie druku, a **KAMP** korzysta z obrysów do adaptacyjnej siatki stołu (\`BED_MESH_CALIBRATE ADAPTIVE=1\`), Smart Park (parkowanie przy wydruku podczas nagrzewania) i adaptacyjnego przedmuchu (purge). Wymaga \`[exclude_object]\` w printer.cfg.
- **Marlin / Prusa / RepRapFirmware**: \`M486\` (anulowanie obiektów).`,
  },
  {
    id: "device",
    title: "Urządzenie: drukarki w sieci",
    body: `Zakładka **Urządzenie** łączy się z drukarkami w sieci lokalnej:

- **Klipper (Moonraker)** – pełna obsługa: status, kamera, sterowanie ruchem i temperaturami, konsola z odpowiedziami drukarki, pliki z miniaturami, historia, makra, awaryjny STOP.
- **OctoPrint** – status, kamera, sterowanie, konsola (bez odpowiedzi), pliki.
- **PrusaLink** – status, wysyłka, pauza, wznowienie, anulowanie.
- **Bambu Lab (LAN)** – status (z warstwami, temperaturą komory i komunikatami HMS), kamera P1/A1 (X1 i H2D nadają RTSPS – program podaje adres do otwarcia np. w VLC), wysyłka ze startem druku, pauza, wznowienie, anulowanie, konsola G-code i sterowanie. Potrzebny numer seryjny i kod dostępu z ekranu drukarki; nowsze firmware wymagają trybu LAN z włączonym trybem deweloperskim. G-code jest wysyłany jako \`.gcode.3mf\` przez FTPS i uruchamiany bez AMS (z zewnętrznej szpuli), a przy wydruku z kilkoma filamentami z AMS (filament 1 → slot 1, 2 → slot 2…), więc profil drukarki musi mieć start G-code przeznaczony dla Bambu.
- **Creality (fabryczne oprogramowanie)** – K1/K2/Ender-3 V3/Hi bez roota: status, wysyłka ze startem, pauza, wznowienie, anulowanie, konsola G-code, kamera (MJPEG, port 8080). Bez hasła – jak Creality Print w sieci lokalnej. Drukarkę z rootem i Moonrakerem dodaj jako Klipper.
- **Marlin przez USB** – drukarka na kablu: G-code jest wysyłany linia po linii z numerami i sumami kontrolnymi (powtórzenia przy błędach transmisji), status z temperaturami, warstwą i postępem, konsola z odpowiedziami, pauza (wstrzymanie wysyłania), anulowanie (wyłącza grzanie), awaryjny STOP. Program musi być otwarty do końca wydruku; nie zmieniaj ustawień tej drukarki w trakcie druku.

**Dodawanie:** „+ Dodaj” → „Wyszukaj drukarki w sieci” (mDNS, skan podsieci z portem Creality 9999, ogłoszenia Bambu Lab i porty USB) albo wpisz adres IP. Klucz API i hasło są zapisywane w systemowym magazynie haseł, nie w pliku.

**Filamenty w drukarce:** dla Bambu Lab (sloty AMS i uchwyt zewnętrzny), Creality (CFS w K2 i uchwyt zewnętrzny) i Klippera ze Spoolmanem (aktywna szpula) karta pokazuje materiał, kolor, nazwę i ilość. **Użyj** ustawia w slicerze preset filamentu, który najlepiej pasuje do szpuli (ten sam materiał, zgodność z wybraną drukarką, słowa z nazwy jak producent czy „Matte”).

**Wysyłka:** po pocięciu użyj „Wyślij do drukarki…”. Jeśli drukarka ma przypisany preset inny niż użyty do cięcia, program ostrzeże przed wysłaniem.

**Bezpieczeństwo:** polecenia ruchu są zablokowane podczas druku. Przycisk **STOP** wysyła natychmiastowe zatrzymanie awaryjne (M112) bez pytania; potem trzeba zrestartować firmware.`,
  },
  {
    id: "multimaterial",
    title: "Druk wielokolorowy",
    body: `Kilka filamentów w jednym wydruku (AMS w Bambu, CFS w Creality, MMU w Prusie, drukarki z kilkoma głowicami):

- W karcie **Filament** kliknij **+ filament** – każdy filament ma numer, kolor (kliknij kwadrat) i preset.
- Na liście **Obiekty** obok nazwy wybierz numer filamentu obiektu. Widok 3D pokazuje obiekty w kolorach filamentów.
- W zakładce **Urządzenie** przycisk **Użyj wszystkich** ustawia filamenty 1, 2, 3… według slotów AMS/CFS (z kolorami).
- Przy zmianie filamentu program wstawia G-code zmiany narzędzia z ustawień drukarki (albo samo \`T1\`, \`T2\`…) i drukuje **wieżę czyszczącą** ([[enable_prime_tower]], [[prime_volume]]).
- Podgląd: tryb kolorów **Filament** pokazuje, co drukuje który filament, a podsumowanie – zużycie każdego i liczbę zmian.
- Filament ścian, wypełnienia i podpór można ustawić osobno ([[wall_filament]], [[support_interface_filament]]).

Zmiany ustawień filamentu w edytorze (✎) dotyczą filamentu 1; pozostałe mają ustawienia swoich presetów i kolor z listy.

Drukarka musi obsługiwać polecenia \`T\`: Bambu z AMS i Creality z CFS robią to same; Klipper bez podajnika zgłosi nieznane polecenie – wtedy wpisz własny [[toolchange_gcode]].`,
  },
  {
    id: "farm",
    title: "Pulpit, kolejka zadań i historia",
    body: `**Pulpit** (pierwsza pozycja na liście drukarek w zakładce **Urządzenie**) pokazuje wszystkie drukarki naraz: stan, postęp, warstwę, czas do końca i temperatury. Kliknięcie nazwy otwiera szczegóły i sterowanie. Stan odświeża monitor w tle co kilka sekund, także gdy pracujesz w innej zakładce. Drukarki Marlin przez USB są odpytywane dopiero po otwarciu połączenia, bo otwarcie portu restartuje płytę.

**Kolejka:** po pocięciu wybierz „Wyślij do drukarki…” → **Do kolejki**. Zadanie może iść na konkretną drukarkę albo na **dowolną z presetem** użytym do cięcia (przypisz preset w ustawieniach drukarki), także w kilku kopiach. Po włączeniu **Wysyłaj automatycznie** program wysyła i uruchamia zadanie, gdy drukarka jest bezczynna.

**Pusta płyta:** po zakończeniu albo anulowaniu wydruku drukarka czeka na potwierdzenie **✓ Płyta pusta**. Kolejka nigdy nie uruchomi druku na płycie z poprzednim wydrukiem.

**Historia** zapisuje wydruki wszystkich drukarek (także uruchomione z ekranu drukarki), gdy program jest otwarty: start, czas, czas szacowany przez slicer, zużycie filamentu i wynik.

**Powiadomienia** systemowe: koniec wydruku, błąd, pauza (np. zmiana filamentu), start zadania z kolejki i błąd wysyłki. Wyłączysz je na pulpicie.`,
  },
  {
    id: "camera",
    title: "Kamera",
    body: `Adres kamery jest pobierany z ustawień drukarki (Moonraker: lista kamer, OctoPrint: ustawienia kamery). Można go też podać ręcznie w oknie edycji drukarki, np. \`http://192.168.1.50:8080/?action=stream\`.

Podgląd działa w **trybie adaptacyjnym**: program pobiera kolejne zdjęcia (\`?action=snapshot\`) i pokazuje każde dopiero po pobraniu w całości. Nie ma więc szarpania ani szarych lub czarnych pasów z niedokończonych klatek strumienia MJPEG. Licznik w rogu pokazuje rzeczywistą liczbę klatek na sekundę. Gdy kamera nie udostępnia zdjęć, używany jest zwykły strumień.`,
  },
];

/** Opisy ustawień (klucz → tekst w tej samej składni co tematy). */
export const SETTING_HELP: Record<string, string> = {
  // Wiele filamentów
  extruder: "Którym filamentem z listy po lewej drukowany jest obiekt. Najwygodniej ustawić to na liście obiektów (pole z numerem obok nazwy). Patrz [[#multimaterial]].",
  wall_filament: "Filament ścian (obwodów); 0 = filament obiektu. Pozwala np. drukować ściany jednym kolorem, a wnętrze tańszym filamentem.",
  sparse_infill_filament: "Filament wypełnienia rzadkiego; 0 = filament obiektu.",
  solid_infill_filament: "Filament wypełnienia pełnego, powierzchni górnych i dolnych; 0 = filament obiektu.",
  support_filament: "Filament podpór; 0 = bieżący (podpory drukuje filament, który akurat jest w dyszy – bez dodatkowych zmian).",
  support_interface_filament: "Filament warstwy styku podpór z modelem; 0 = bieżący. Filament rozpuszczalny lub „odklejający się” (np. PETG pod PLA) ułatwia usuwanie podpór.",
  enable_prime_tower: "Wieża czyszcząca: po każdej zmianie filamentu nowy filament wypłukuje resztki poprzedniego w wieży obok modeli, zamiast w modelu. Bez niej pierwsze milimetry nowego koloru mogą mieć domieszkę starego.",
  prime_volume: "Ile filamentu (mm³) wytłoczyć w wieży po każdej zmianie. Przy przejściu z ciemnego na jasny kolor potrzeba więcej (100–300 mm³). Drukarki Bambu same płuczą dyszę przy zmianie – wystarczy mniej.",
  prime_tower_width: "Szerokość wieży (X). Głębokość wynika z objętości czyszczenia.",
  prime_tower_brim_width: "Brim wokół wieży na pierwszej warstwie – wysoka, wąska wieża łatwo się odkleja.",
  wipe_tower_x: "Położenie wieży (lewy dolny róg). -1 = automatycznie, najbliżej modeli w wolnym miejscu; wieżę nachodzącą na model program przesuwa.",
  wipe_tower_y: "Położenie wieży (lewy dolny róg). -1 = automatycznie.",
  single_extruder_multi_material: "Jedna dysza, do której podajnik (AMS, CFS, MMU) podaje kolejne filamenty. Liczba filamentów wynika wtedy z listy filamentów, a temperatura dyszy zmienia się razem z filamentem. Wyłącz dla drukarek z kilkoma głowicami (IDEX, zmieniacz narzędzi).",
  machine_load_filament_time: "Czas ładowania filamentu przy zmianie – do szacowania czasu druku.",
  machine_unload_filament_time: "Czas wyładowania filamentu przy zmianie – do szacowania czasu druku.",
  // Drukarka – ogólne
  bed_shape: "Kształt powierzchni roboczej: prostokątny albo okrągły (drukarki delta).",
  bed_size_x: "Szerokość stołu w osi X. Dla stołu okrągłego – jego średnica. Używana do sprawdzania, czy model mieści się na stole.",
  bed_size_y: "Głębokość stołu w osi Y.",
  bed_origin:
    "Gdzie leży punkt X0 Y0: w rogu stołu (większość drukarek kartezjańskich i CoreXY) albo na środku (delta, niektóre maszyny z RepRapFirmware).",
  max_print_height: "Maksymalna wysokość wydruku. Model wyższy niż ta wartość zostanie odrzucony przy cięciu.",
  kinematics: "Budowa mechaniki drukarki. Informacyjnie – wpływa na szacowanie czasu i limity osi.",
  gcode_flavor:
    "Dialekt G-code firmware'u. **klipper** dodaje `SET_PRINT_STATS_INFO` i etykiety `EXCLUDE_OBJECT` (KAMP, anulowanie obiektów); **marlin2**, **prusa** i **reprapfirmware** używają `M486`. Wpływa też na składnię przyspieszeń. Patrz [[#metadata]].",
  extruder_count: "Liczba ekstruderów (głowic). Obecnie drukowane jest tylko pierwszym.",
  use_relative_e:
    "Ekstruzja we współrzędnych względnych (`M83`). Zalecane dla Klippera i nowszego Marlina – mniejsze ryzyko błędów zaokrągleń w długich wydrukach.",
  binary_gcode: "Binarny G-code (.bgcode) dla drukarek Prusa – mniejsze pliki i szybsze przetwarzanie. Jeszcze nieobsługiwany.",
  thumbnails:
    "Miniatury zapisywane w G-code, w składni PrusaSlicera: `SZERxWYS/FORMAT`, rozdzielone przecinkami, np. `96x96/PNG, 300x300/PNG`. Formaty: PNG i QOI (drukarki Prusa). Pusta wartość wyłącza miniatury. Patrz [[#metadata]].",
  printer_notes: "Dowolne notatki o drukarce. Nie trafiają do G-code.",

  // Ekstruder
  nozzle_diameter: "Średnica dyszy. Od niej zależą domyślne szerokości linii i limity wysokości warstwy.",
  min_layer_height: "Najmniejsza sensowna wysokość warstwy dla tej dyszy (ostrzeżenie przy niższej).",
  max_layer_height: "Największa wysokość warstwy dla tej dyszy – zwykle ok. 75% jej średnicy.",
  retraction_length:
    "Ile milimetrów filamentu cofnąć przed ruchem jałowym, żeby nie ciekło z dyszy. Direct drive: 0,4–1 mm, bowden: 3–6 mm.",
  retraction_speed: "Prędkość cofania filamentu przy retrakcji.",
  deretraction_speed: "Prędkość ponownego wysuwania filamentu po retrakcji. 0 = taka sama jak [[retraction_speed]].",
  z_hop:
    "Podniesienie dyszy na czas ruchu jałowego po retrakcji – dysza nie zahacza o wydruk. 0 = wyłączone. Zbyt duże może powodować nitkowanie.",
  retract_before_travel: "Retrakcja tylko przed ruchem jałowym dłuższym niż ta wartość. Krótsze przejazdy odbywają się bez niej.",
  retract_on_layer_change: "Retrakcja przy każdej zmianie warstwy – zmniejsza ryzyko kropli w miejscu przejścia na wyższą warstwę.",
  wipe: "Wycieranie dyszy o ostatnią ścieżkę podczas retrakcji. Jeszcze nieobsługiwane.",

  // Limity
  machine_max_speed_x: "Maksymalna prędkość osi X, jaką dopuszcza firmware. Używana w szacowaniu czasu.",
  machine_max_speed_y: "Maksymalna prędkość osi Y.",
  machine_max_speed_z: "Maksymalna prędkość osi Z – używana także do ruchów zmiany warstwy i z-hopu.",
  machine_max_speed_e: "Maksymalna prędkość ekstrudera.",
  machine_max_acceleration_x: "Maksymalne przyspieszenie osi X w firmware.",
  machine_max_acceleration_y: "Maksymalne przyspieszenie osi Y.",
  machine_max_acceleration_z: "Maksymalne przyspieszenie osi Z.",
  machine_max_acceleration_e: "Maksymalne przyspieszenie ekstrudera.",
  machine_max_acceleration_extruding:
    "Limit przyspieszenia podczas drukowania. Używany do szacowania czasu, gdy [[default_acceleration]] = 0.",
  machine_max_acceleration_travel: "Limit przyspieszenia ruchów jałowych.",
  machine_max_jerk_x: "Jerk (nagła zmiana prędkości bez hamowania) osi X. W Klipperze odpowiada mu square_corner_velocity.",
  machine_max_jerk_y: "Jerk osi Y.",
  machine_max_jerk_z: "Jerk osi Z.",
  machine_max_jerk_e: "Jerk ekstrudera.",
  filament_shrink:
    "Skurcz filamentu w XY po ostygnięciu: 99,5% oznacza, że wydruk wychodzi o 0,5% mniejszy. Model jest powiększany o 100/skurcz. Policzy go kreator „Wymiary i otwory” (Kalibracja…).",
  filament_shrinkage_compensation_z:
    "Skurcz filamentu w osi Z – jak skurcz XY, dla wysokości modelu.",
  xy_contour_compensation:
    "Przesunięcie obrysów zewnętrznych w XY [mm na stronę]. Ujemne zmniejsza obiekt, gdy filament się rozlewa i wymiary zewnętrzne wychodzą za duże. Nie zmienia otworów.",
  xy_hole_compensation:
    "Powiększenie otworów pionowych w XY [mm na stronę]. Dodatnie powiększa otwory, które zwykle wychodzą za małe.",
  horizontal_hole_compensation:
    "Podnosi stropy nad pustką (górna połowa otworów równoległych do stołu, mosty) o podaną wysokość – kompensuje ich opadanie, przez które otwór poziomy wychodzi owalny. Zaokrąglane do pełnych warstw. Policzy ją kreator „Otwory poziome”.",
  machine_square_corner_velocity:
    "Klipper: prędkość, z jaką drukarka przejeżdża narożnik 90° (square_corner_velocity z printer.cfg). Używana do szacowania czasu zamiast jerku, gdy wybrany jest G-code Klippera.",
  machine_min_cruise_ratio:
    "Klipper: minimum_cruise_ratio – jaka część krótkiego ruchu ma przebiegać ze stałą prędkością (dawniej max_accel_to_decel). Wpływa na szacowany czas.",

  // G-code drukarki
  start_gcode:
    "Polecenia wykonywane przed drukiem. Można używać zmiennych w nawiasach klamrowych, np. `{nozzle_temperature_initial_layer[0]}`. Gdy zawiera makro `START_PRINT`/`PRINT_START`, program nie dodaje własnego nagrzewania. Etykiety obiektów są wstawiane przed nim, więc KAMP ma je już przy kalibracji.",
  end_gcode: "Polecenia wykonywane po zakończeniu druku (np. `END_PRINT`, odjazd głowicy, wyłączenie grzania).",
  before_layer_change_gcode: "Polecenia przed przejściem na kolejną warstwę. Zmienne: `{layer_num}`, `{layer_z}`, `{total_layer_count}`.",
  layer_change_gcode: "Polecenia zaraz po zmianie warstwy (po ruchu w Z), np. zdjęcie do timelapse'u.",
  toolchange_gcode: "Polecenia zmiany narzędzia (drukarki wieloekstruderowe).",
  pause_gcode: "Polecenie pauzy wstawiane w zaplanowanych miejscach (np. `M601` albo `PAUSE`).",

  // Filament
  filament_type: "Rodzaj materiału (PLA, PETG, ABS…). Zapisywany w metadanych G-code i pokazywany przez Mainsail/Fluidd.",
  filament_vendor: "Producent filamentu.",
  filament_colour: "Kolor filamentu – używany w podglądzie i jako kolor modelu na miniaturach w G-code.",
  filament_diameter: "Średnica filamentu (zwykle 1,75 mm). Wpływa bezpośrednio na ilość podawanego materiału.",
  filament_density: "Gęstość materiału – do przeliczenia długości na gramy. PLA ≈ 1,24, PETG ≈ 1,27, ABS ≈ 1,04 g/cm³.",
  filament_cost: "Cena za kilogram – do wyliczenia kosztu wydruku.",
  filament_flow_ratio:
    "Mnożnik ilości wytłaczanego materiału. Zmniejsz, gdy górne powierzchnie są przeciśnięte; zwiększ, gdy widać szpary między liniami. Zwykle 0,95–1,0.",
  filament_max_volumetric_speed:
    "Najwięcej mm³ materiału na sekundę, jakie hotend jest w stanie stopić. Program obniża prędkości tak, żeby go nie przekroczyć. Typowo: PLA 12–20 (szybkie hotendy do 30+), PETG 8–15, TPU 3–5.",
  pressure_advance:
    "Kompensacja ciśnienia w dyszy (Klipper: pressure advance, Marlin: linear advance). 0 = nie ustawiaj (wartość z firmware).",
  filament_soluble: "Materiał rozpuszczalny (np. PVA) – przydatny jako interfejs podpór.",
  nozzle_temperature: "Temperatura dyszy od drugiej warstwy.",
  nozzle_temperature_initial_layer: "Temperatura dyszy na pierwszej warstwie – często o 5 °C wyższa dla lepszej przyczepności.",
  bed_temperature: "Temperatura stołu od drugiej warstwy.",
  bed_temperature_initial_layer: "Temperatura stołu na pierwszej warstwie.",
  chamber_temperature: "Docelowa temperatura komory (drukarki z aktywnym grzaniem). 0 = bez kontroli.",
  fan_min_speed: "Prędkość wentylatora chłodzącego wydruk na zwykłych warstwach.",
  fan_max_speed: "Prędkość wentylatora na krótkich warstwach (gdy czas warstwy jest poniżej [[slow_down_layer_time]]).",
  overhang_fan_speed: "Prędkość wentylatora na mostach i nawisach.",
  disable_fan_first_layers: "Przez tyle pierwszych warstw wentylator jest wyłączony – lepsza przyczepność do stołu.",
  slow_down_layer_time:
    "Gdy warstwa drukowałaby się krócej niż ta wartość, program ją spowalnia, żeby poprzednia zdążyła ostygnąć (małe modele, czubki).",
  slow_down_min_speed: "Dolna granica prędkości przy spowalnianiu krótkich warstw.",
  filament_start_gcode: "Polecenia po G-code startowym, specyficzne dla filamentu (np. inny pressure advance).",
  filament_end_gcode: "Polecenia przed G-code końcowym, specyficzne dla filamentu.",

  // Proces – jakość
  layer_height: "Grubość jednej warstwy. Niższa = gładsze ścianki i dłuższy druk. Typowo 0,1–0,3 mm dla dyszy 0,4.",
  initial_layer_height: "Grubość pierwszej warstwy. Nieco grubsza wybacza nierówności stołu.",
  line_width: "Domyślna szerokość linii. Zwykle 100–120% średnicy dyszy.",
  initial_layer_line_width: "Szerokość linii pierwszej warstwy – szersza linia lepiej przylega do stołu.",
  outer_wall_line_width: "Szerokość linii zewnętrznego obwodu. Węższa daje dokładniejszą powierzchnię.",
  inner_wall_line_width: "Szerokość linii wewnętrznych obwodów.",
  infill_line_width: "Szerokość linii wypełnienia (rzadkiego i pełnego).",
  top_surface_line_width: "Szerokość linii górnej powierzchni.",
  seam_position:
    "Gdzie zaczyna się i kończy każdy obwód (szew): **aligned** – w jednej linii, **nearest** – najbliżej poprzedniej pozycji, **rear** – z tyłu modelu, **random** – losowo (rozprasza szew).",
  resolution: "Dokładność upraszczania konturów. Mniejsza wartość = więcej punktów i większy plik G-code.",
  elephant_foot_compensation:
    "Pomniejsza obrys pierwszej warstwy o tyle, żeby skompensować „stopę słonia” (rozlanie dolnej warstwy pod naciskiem dyszy).",

  adaptive_layer_height:
    "Grubość każdej warstwy jest dobierana do kształtu modelu: na ścianach pionowych warstwy są grubsze (szybciej), a na łagodnych skosach, kopułach i zaokrągleniach cieńsze (gładko, bez widocznych schodków). Zakres wyznaczają [[min_layer_height]] i [[max_layer_height]] drukarki, a jak mocno warstwy cienieją – [[adaptive_layer_quality]]. Działa dla całej płyty; [[layer_height]] z zakresów wysokości obiektu ma pierwszeństwo. Efekt widać w podglądzie po pokolorowaniu wg wysokości warstwy.",
  adaptive_layer_quality:
    "Dla [[adaptive_layer_height]]: 0% – najszybciej (warstwy do [[max_layer_height]], na skosach umiarkowanie cieńsze), 100% – najgładziej (warstwy nie grubsze niż [[layer_height]], na skosach najcieńsze). 50% to rozsądny kompromis.",

  // Ściany
  wall_loops: "Liczba obwodów (ścian) wokół każdej warstwy. Więcej obwodów = mocniejszy wydruk. Typowo 2–4.",
  wall_sequence:
    "Kolejność drukowania obwodów: **inner_outer** – od środka (lepsza powierzchnia, nawisy podparte), **outer_inner** – od zewnątrz (dokładniejsze wymiary), **inner_outer_inner** – najpierw obwody od trzeciego w głąb, potem zewnętrzny, na końcu drugi: zewnętrzny ma oparcie, a nie jest wypychany przez sąsiedni (dokładne wymiary i dobra powierzchnia; od 3 obwodów).",
  top_shell_layers: "Liczba pełnych warstw pod górną powierzchnią. Za mało = prześwitujące wypełnienie.",
  bottom_shell_layers: "Liczba pełnych warstw od dołu.",
  detect_thin_wall:
    "Fragmenty węższe niż linia obwodu zewnętrznego (cienkie żebra, ostre czubki, drobne napisy) są drukowane jedną linią środkową o **zmiennej szerokości**, dopasowanej do grubości fragmentu (najmniej ok. 80% szerokości linii). Wyłączone – takie fragmenty są pomijane. Patrz [[#thin]].",
  gap_fill:
    "Wąskie szczeliny między obwodami, w których nie mieści się kolejny obwód ani wypełnienie (np. w ostrych narożnikach i ścianach o grubości „pomiędzy”), są wypełniane linią o **zmiennej szerokości** prowadzoną środkiem szczeliny. Prędkość: [[gap_fill_speed]]. Patrz [[#thin]].",
  spiral_mode:
    "Tryb wazy: po warstwach dolnych ([[bottom_shell_layers]]) drukowany jest tylko jeden obwód zewnętrzny, a dysza wznosi się płynnie w trakcie każdego okrążenia – jedna ciągła spirala bez szwu, retrakcji i przeskoków między warstwami. Bez wypełnienia i górnej powierzchni. Model powinien mieć jeden obrys na każdej wysokości (wazon, doniczka, klosz).",
  brick_layers:
    "Na co drugiej warstwie o jeden obwód mniej, za to szerszy (np. 3 × 0,45 ↔ 2 × 0,65 mm), więc styki obwodów wypadają naprzemiennie jak cegły w murze. Ściany są mocniejsze i trudniej je rozwarstwić. Patrz [[#brick]].",

  // Wypełnienie
  sparse_infill_density: "Gęstość wypełnienia wnętrza. 10–20% dla modeli dekoracyjnych, 30–50% dla części użytkowych.",
  sparse_infill_pattern:
    "Wzór wypełnienia:\n\n- **grid** – kratka, szybka i mocna;\n- **lines** / **rectilinear** – linie, najszybsze, najsłabsze w poprzek;\n- **cubic** – trzy kierunki przesuwane z wysokością: w przestrzeni sześciany stojące na wierzchołku, wytrzymałość podobna we wszystkich kierunkach, bez krzyżowania linii w jednej warstwie;\n- **gyroid** – falista powierzchnia minimalna: izotropowy, dobrze znosi obciążenia z każdej strony, dobry do TPU;\n- **honeycomb** – plaster miodu: bardzo sztywny, wolniejszy;\n- **lightning** – tylko tam, gdzie podpiera górne powierzchnie, zbiegając do ścian pod kątem 45° – najmniej materiału i czasu, dla modeli dekoracyjnych;\n- **concentric** – pętle równoległe do ścian.",
  top_surface_pattern: "Wzór górnej powierzchni. **monotonic** daje równą, jednolicie błyszczącą powierzchnię; **concentric** – pętle wzdłuż krawędzi.",
  bottom_surface_pattern: "Wzór dolnej powierzchni (pierwsza warstwa).",
  infill_direction: "Kąt linii wypełnienia względem osi X.",
  infill_wall_overlap: "Jak bardzo wypełnienie zachodzi na wewnętrzny obwód (w % szerokości linii) – lepsze połączenie.",
  ironing_type:
    "Prasowanie: po wydrukowaniu górnej powierzchni dysza przejeżdża po niej drugi raz gęstymi liniami z bardzo małym przepływem i wygładza ją. **top** – wszystkie górne powierzchnie, **topmost** – tylko najwyższe (nad którymi nie ma już nic), **all** – wszystkie pełne powierzchnie. Wydłuża druk.",
  ironing_flow: "Ile materiału podawać przy prasowaniu, w % zwykłego przepływu. 10–20%: za mało zostawia rowki, za dużo – nadlewki.",
  ironing_spacing: "Odstęp linii prasowania. Mniejszy = gładsza powierzchnia i dłuższe prasowanie. Typowo 0,1 mm.",
  ironing_speed: "Prędkość prasowania.",

  // Prędkości
  outer_wall_speed: "Prędkość zewnętrznego obwodu. Wolniej = ładniejsza powierzchnia.",
  inner_wall_speed: "Prędkość wewnętrznych obwodów.",
  sparse_infill_speed: "Prędkość rzadkiego wypełnienia. Ograniczona przez [[filament_max_volumetric_speed]].",
  solid_infill_speed: "Prędkość pełnego wypełnienia.",
  top_surface_speed: "Prędkość górnej powierzchni.",
  bridge_speed: "Prędkość mostów (linii w powietrzu). Wolniej = mniej opadania.",
  gap_fill_speed: "Prędkość wypełniania wąskich szczelin.",
  reduce_infill_retraction:
    "Przejazd, który nie wychodzi poza obrys modelu (np. między liniami wypełnienia albo z obwodu do wypełnienia), odbywa się **bez retrakcji i podnoszenia dyszy** – ewentualna nitka zostaje wewnątrz wydruku. Retrakcja jest tylko przy przejazdach nad pustym miejscem. Krótszy druk, mniej zużycia filamentu w ekstruderze. Patrz [[#travel]].",
  reduce_crossing_wall:
    "Gdy prosty przejazd przeciąłby ścianę zewnętrzną (np. w literze U, wokół otworu), dysza objeżdża wewnątrz modelu – po najkrótszej drodze wzdłuż wklęsłych narożników – zamiast przejeżdżać nad powierzchnią i zostawiać na niej ślad. Objazdy dłuższe niż ok. 3 × prosta są zastępowane zwykłym przejazdem z retrakcją. Patrz [[#travel]].",
  support_speed: "Prędkość podstawy podpór.",
  support_interface_speed: "Prędkość interfejsu podpór (warstwy stykające się z modelem).",
  initial_layer_speed: "Maksymalna prędkość na pierwszej warstwie.",
  travel_speed: "Prędkość ruchów jałowych (bez ekstruzji).",
  bridge_flow: "Mnożnik przepływu na mostach. Nieco mniejszy niż 1 daje cieńsze, mniej opadające linie.",

  // Przyspieszenia
  default_acceleration: "Przyspieszenie ustawiane poleceniem `M204` podczas druku. 0 = nie ustawiaj (wartość z firmware).",
  outer_wall_acceleration: "Przyspieszenie na zewnętrznym obwodzie – mniejsze ogranicza ringing (falowanie powierzchni).",
  travel_acceleration: "Przyspieszenie ruchów jałowych.",
  initial_layer_acceleration: "Przyspieszenie na pierwszej warstwie.",

  // Podpory
  enable_support: "Generuje podpory pod nawisami. Patrz [[#supports]].",
  support_type: "**normal** – podpory pionowe, **tree** – drzewiaste (mniej materiału, łatwiej usunąć). Patrz [[#supports]].",
  support_threshold_angle:
    "Kąt nawisu, od którego potrzebna jest podpora, mierzony od pionu. 45° = wszystko bardziej poziome niż 45° dostaje podporę.",
  support_on_build_plate_only: "Podpory tylko tam, gdzie mogą stać na stole – bez podpór opartych na modelu.",
  support_top_z_distance:
    "Pionowa szczelina między górą podpory a modelem. Większa = łatwiej oderwać, gorsza powierzchnia pod spodem. Zwykle równa wysokości warstwy.",
  support_interface_layers: "Liczba gęstych warstw interfejsu bezpośrednio pod modelem.",
  support_bottom_z_distance: "Szczelina między modelem a podporą stojącą na nim.",
  support_object_xy_distance: "Odstęp poziomy podpory od ścian modelu.",
  support_base_pattern_spacing: "Odstęp między liniami podstawy podpór. Większy = mniej materiału, słabsza podpora.",
  support_interface_spacing: "Odstęp linii interfejsu. Mniejszy = gładsza powierzchnia pod nawisem.",
  support_line_width: "Szerokość linii podpór.",
  tree_support_branch_angle: "Maksymalne pochylenie gałęzi od pionu. Większy kąt = gałęzie sięgają dalej, ale są mniej stabilne.",
  tree_support_branch_distance: "Odstęp między czubkami gałęzi pod nawisem.",
  tree_support_tip_diameter: "Średnica czubka gałęzi przy modelu – mniejsza zostawia mniejsze ślady.",
  tree_support_branch_diameter: "Maksymalna średnica gałęzi/pnia.",
  tree_support_branch_diameter_angle: "Jak szybko gałęzie grubieją w dół (kąt stożka).",

  // Przyczepność
  skirt_loops: "Liczba linii skirtu – obrysu wokół modeli, który przygotowuje dyszę do druku. 0 = bez skirtu.",
  skirt_distance: "Odległość skirtu od modelu.",
  brim_type: "Brim – rondo wokół pierwszej warstwy modelu, poprawia przyczepność i ogranicza odkształcenia: **outer**, **inner**, **both**, **none**.",
  brim_width: "Szerokość brimu.",

  // Zaawansowane
  print_sequence: "**by_layer** – wszystkie obiekty warstwa po warstwie, **by_object** – obiekt po obiekcie (jeszcze nieobsługiwane).",
  label_objects:
    "Zapisuje w G-code nazwy i obrysy obiektów: w Klipperze `EXCLUDE_OBJECT_DEFINE/START/END` (anulowanie obiektu, KAMP: adaptacyjna siatka stołu, Smart Park, adaptacyjny purge), w innych firmware'ach `M486`. Patrz [[#metadata]].",
};

const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** Tekst pomocy → HTML (tylko nasz statyczny tekst; odnośniki jako `<a data-help>`). */
export function renderHelp(text: string, label: (key: string) => string, topic: (id: string) => string): string {
  const inline = (s: string) =>
    esc(s)
      .replace(/`([^`]+)`/g, "<code>$1</code>")
      .replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>")
      .replace(/\*([^*]+)\*/g, "<i>$1</i>")
      .replace(/\[\[#([\w-]+)\]\]/g, (_, id) => `<a href="#" data-topic="${id}">${esc(topic(id))}</a>`)
      .replace(/\[\[([\w]+)\]\]/g, (_, k) => `<a href="#" data-key="${k}">${esc(label(k))}</a>`);
  return text
    .split(/\n\s*\n/)
    .map((block) => {
      const img = block.trim().match(/^\[\[img:([\w-]+)\]\]$/);
      if (img) return figure(img[1]);
      const lines = block.split("\n");
      if (lines.every((l) => l.trim().startsWith("- "))) {
        return `<ul>${lines.map((l) => `<li>${inline(l.trim().slice(2))}</li>`).join("")}</ul>`;
      }
      return `<p>${inline(block)}</p>`;
    })
    .join("");
}
