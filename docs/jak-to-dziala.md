# Realizator podcastowy: jak to działa

Wtyczka `moonbase.podcast`, wersja 0.1.0, API wtyczek 1.

## Co robi

- Decyduje, która scena jest na Programie i kiedy następuje zmiana.
- Pokazuje osobę, która mówi. W ciszy i przy rozmowie pokazuje ujęcie ogólne.
- Schodzi z kamery z zasłoniętym obiektywem.
- Schodzi ze zbliżenia, na którym nie widać twarzy.
- Zapowiada zmianę, zanim ją zrobi. Zapowiedź możesz anulować.

Bridge niczego nie mierzy i nie pilnuje czasów. Robi to wtyczka. Bridge wykonuje cięcie, jeśli wolno ciąć.

## Jak rozmawia z Bridge

Wtyczka to osobny program. Bridge go uruchamia.

- Wiadomości to linie JSON: Bridge pisze na stdin wtyczki, wtyczka odpowiada na stdout.
- Obrazy z kamer wtyczka pobiera po HTTP z `127.0.0.1`.
- stderr to dziennik wtyczki.
- Gdy Bridge zamknie stdin, wtyczka kończy pracę.

| Od Bridge | Znaczenie |
| --- | --- |
| `hello` | początek rozmowy |
| `stage` | osoby, kamery, mikrofony, dostępne sceny |
| `settings` | wartości ustawień |
| `state` | tryb, pauza, czy wolno ciąć, scena na Programie |
| `levels` | poziomy mikrofonów, około 15 razy na sekundę |
| `cut.result` | czy cięcie przeszło |
| `next.cancelled` | anulowałeś zapowiedź |

| Od wtyczki | Znaczenie |
| --- | --- |
| `ready` | gotowa |
| `status` | oceny scen i sygnały, 5 razy na sekundę |
| `next` | zapowiedź (albo jej wycofanie, gdy `id` jest puste) |
| `cut` | zrób cięcie |

### Przykład

Prawdziwe wiadomości programu. Anna mówi, na Programie jest ujęcie ogólne. `>` to Bridge, `<` to wtyczka. `stage` i poziomy pominięte.

```text
> {"type":"hello","api":1,"bridge":{"version":"0.4.0"}}
< {"type":"ready","api":1}
> {"type":"state","mode":"auto","paused":false,"canCut":true,"programSceneId":"s-wide","session":"running","cause":"start"}
< {"type":"next","id":"n-1","sceneId":"s-anna","inMs":500,"reason":{"code":"speaker","personId":"anna","cameraId":"cam-anna"}}
< {"type":"cut","sceneId":"s-anna","next":"n-1","reason":{"code":"speaker","personId":"anna","cameraId":"cam-anna"}}
> {"type":"cut.result","sceneId":"s-anna","ok":true}
```

## Narzędzia

Każde narzędzie możesz wyłączyć i nadać mu wagę od 0 do 5. Waga 0 działa jak wyłączenie.

### Ocena sceny

Trzy narzędzia budują ocenę od 0 do 1. To średnia ważona:

```text
ocena = (waga_mówi × mówi + waga_ujęcia × ujęcie + waga_priorytetu × priorytet) / suma wag
```

Dwa narzędzia to kary. Mnożą ocenę przez `1 - waga/5 × (1 - wartość)`, gdzie wartość to 0 (źle) albo 1 (dobrze). Waga 5 zeruje ocenę. Waga 3 zostawia 40%.

### Kto mówi (`speaker`, waga 5)

Mierzy: poziom RMS mikrofonów z przypisaną osobą, po suwaku i wyciszeniu miksera.

Osoba mówi, gdy jej mikrofon:

1. ma co najmniej próg mowy (domyślnie -40 dB), i
2. jest najwyżej 12 dB cichszy od najgłośniejszego mikrofonu (to odsiewa przesłuch).

Po ostatnim takim odczycie osoba liczy się jeszcze przez czas podtrzymania (domyślnie 1000 ms).

| Sytuacja | Wartość dla sceny |
| --- | --- |
| nikt nie mówi albo scena bez osób | 0,5 |
| scena nie pokazuje nikogo z mówiących | 0 |
| scena pokazuje mówiących | 0,5 + 0,5 × (pokazani / mówiący) |

Ustawiasz: włączone, waga, próg mowy (-60 do 0 dB), podtrzymanie (0 do 5000 ms).

Sygnały: `speaking` (mówi albo nie) i `audio_level` (poziom: -60 dB to 0, 0 dB to 1).

### Rodzaj ujęcia (`shot`, waga 3)

Niczego nie mierzy. Korzysta z rodzaju kamery ze studia.

| Kamera | Kiedy 1 | Inaczej |
| --- | --- | --- |
| zbliżenie | mówi dokładnie jedna osoba i kamera na nią patrzy | 0 |
| ogólne | nie mówi dokładnie jedna osoba (cisza albo kilka) | 0 |
| średnie i nieznane | zawsze 0,5 | |

Scena z kilkoma kamerami dostaje średnią. Ustawiasz: włączone, waga.

### Priorytet kamer (`priority`, waga 1)

Priorytet kamery 1 to 0, priorytet 5 to 1. Brak priorytetu liczy się jak 3. Scena dostaje średnią z kamer. Ustawiasz: włączone, waga.

### Zasłonięty obiektyw (`occlusion`, kara, waga 5)

Mierzy: mały szary obraz (64 piksele szerokości) każdej kamery z dostępnych scen.

Obraz uznaje się za zasłonięty, gdy:

- średnia jasność (0 do 255) jest poniżej progu ciemności (domyślnie 20), albo
- obraz jest płaski: średnia różnica sąsiednich pikseli poniżej 2 i odchylenie jasności poniżej 16.

Kamera zostaje uznana za zasłoniętą, gdy tak jest nieprzerwanie przez czas do reakcji (domyślnie 1000 ms). Wraca po 2000 ms czystych obrazów. Przerwa w obrazach dłuższa niż 1 s zaczyna liczenie od nowa. Zamrożony obraz nie daje nowych odczytów, a sygnał wygasa po 1,5 s.

Ustawiasz: włączone, waga, próg ciemności (0 do 60), czas do reakcji (500 do 5000 ms). Sygnał: `occluded`.

### Twarz w kadrze (`face`, kara, waga 3)

Mierzy: czy model znajduje twarz na obrazie 320 pikseli, 2 razy na sekundę.

- Dotyczy tylko kamer typu zbliżenie i średnie, które mają przypisaną osobę.
- Model sprawdza, czy jest jakakolwiek twarz. Nie rozpoznaje, czyja.
- Kara działa, gdy twarzy nie ma przez czas do reakcji (domyślnie 2000 ms).
- Twarz wraca po 500 ms. Kamera bez odczytów liczy się jako "z twarzą".

Ustawiasz: włączone, waga, czas do reakcji (500 do 10000 ms), pewność wykrycia (0,5 do 0,95; domyślnie 0,7). Sygnał: `face_visible`.

Jeśli brakuje biblioteki albo modelu, albo nie da się ich załadować, narzędzie się wyłącza i pisze o tym raz w dzienniku. To samo po awarii modelu albo po 3 nieudanych próbach z rzędu. Reszta wtyczki działa dalej. Model ma własny wątek. Awarii samego kodu natywnego (np. naruszenia pamięci w bibliotece) nie da się przechwycić: wtedy kończy się cała wtyczka, a Bridge przechodzi na tryb ręczny.

## Decyzja i zapowiedź

Oceny liczone są 20 razy na sekundę, w każdym trybie. Cięcie i zapowiedź tylko wtedy, gdy Bridge mówi, że wolno ciąć (`canCut`).

1. Wtyczka szuka najlepszej sceny. Musi być lepsza od obecnej o co najmniej przewagę do zmiany (0,15).
2. Cięcie nie może być wcześniej niż: teraz + zapowiedź (500 ms), ostatnia zmiana Programu + najkrótsze ujęcie (3000 ms), koniec blokady po Twoim wyborze.
3. Wysyła `next` z czasem `inMs` do cięcia.
4. Cały czas sprawdza, czy scena dalej prowadzi. Jeśli nie, wycofuje zapowiedź.
5. Gdy czas minie, wysyła `cut`.

Przy zapowiedzi ustawionej na 0 i minionym najkrótszym ujęciu cięcie następuje od razu, bez `next`.

### Dlaczego zapowiedź 500 ms

To mniej więcej czas reakcji człowieka i odsiewa bardzo krótkie przeskoki ocen. Nie odsiewa kaszlnięcia, bo podtrzymanie głosu (1000 ms) trzyma krótki dźwięk jako mowę. Jeśli chcesz mieć czas na anulowanie, zwiększ zapowiedź.

### Przykład z liczbami

Trzy sceny: Anna (zbliżenie, priorytet 4), Marek (zbliżenie, priorytet 4), Ogólne (priorytet 3). Domyślne wagi 5, 3, 1.

Mówi Anna:

| Scena | mówi | ujęcie | priorytet | ocena |
| --- | --- | --- | --- | --- |
| Anna | 1 | 1 | 0,75 | (5 + 3 + 0,75) / 9 = 0,97 |
| Ogólne | 1 | 0 | 0,5 | (5 + 0 + 0,5) / 9 = 0,61 |
| Marek | 0 | 0 | 0,75 | 0,75 / 9 = 0,08 |

Na Programie jest Ogólne. Anna prowadzi o 0,36, więcej niż 0,15. Wtyczka zapowiada scenę Anny i po 500 ms tnie.

Cisza: Ogólne 0,67, zbliżenia 0,36. Po najkrótszym ujęciu wraca ujęcie ogólne.

Twarz Anny znika (waga 3): jej scena ma 0,97 × 0,4 = 0,39. Ogólne prowadzi o 0,22, więc wtyczka schodzi.

Obiektyw Anny zasłonięty (waga 5): jej scena ma 0.

### Uwaga: zmiana mówcy bez pauzy

Marek zaczyna w chwili, gdy Anna kończy. Przez 1 s (podtrzymanie) oboje liczą się jako mówiący. Wtedy prowadzi Ogólne (0,94 wobec 0,50). Przy domyślnych ustawieniach wtyczka idzie więc na Ogólne, czeka 3 s (najkrótsze ujęcie) i dopiero idzie na Marka. Zapowiedź dłuższa niż podtrzymanie (np. 1200 ms) omija Ogólne, ale reakcja jest wolniejsza. Krótsze podtrzymanie też to zmienia.

### Ile trwa reakcja

Przy domyślnych ustawieniach, gdy najkrótsze ujęcie już minęło:

| Zdarzenie | Około |
| --- | --- |
| ktoś zaczyna mówić | 0,5 s |
| zasłonięty obiektyw | 1,5 do 2 s |
| brak twarzy | 2,5 do 3 s |

### Twój udział

| Robisz | Wtyczka |
| --- | --- |
| wybierasz dostępną scenę w trybie auto | nie rusza jej przez 8 s (ustawienie), potem działa dalej |
| anulujesz zapowiedź | przez 8 s nie proponuje tej sceny; może od razu zaproponować inną |
| wstrzymujesz albo przechodzisz na ręczny | nie tnie; po zmianie trybu albo pauzy zapomina blokady z dwóch wierszy wyżej |
| wybierasz scenę niedostępną (np. przerwę) | Bridge sam wstrzymuje automat |
| zmieniasz ustawienie | działa od razu; zapowiedź jest wycofana i liczona od nowa |

Inne zasady:

- Program pokazuje scenę spoza listy dostępnych, a wolno ciąć: wtyczka schodzi z niej od razu, bez zapowiedzi.
- Bridge odmówił cięcia: następna próba po 1 s. Brak odpowiedzi przez 2 s liczy się jak odmowa.
- Edycja tego samego projektu nie zeruje liczników. Inny projekt zeruje wszystko.

### Najdłuższe ujęcie

Domyślnie wyłączone (0). Gdy włączone: po tym czasie wtyczka pokazuje inną scenę bez kary, która ma ujęcie ogólne albo wszystkie mówiące osoby (w ciszy: wszystkie z obecnej sceny). Jeśli takiej nie ma, zostaje.

### Powody na tablicy

| Kod | Tekst |
| --- | --- |
| `speaker` | mówi |
| `silence_wide` | cisza, ujęcie ogólne |
| `camera_occluded` | zasłonięty obiektyw |
| `face_missing` | brak twarzy |
| `long_shot` | długie ujęcie |
| `score` | najlepsza ocena |

## Ustawienia ogólne

| Ustawienie | Zakres | Domyślnie |
| --- | --- | --- |
| Najkrótsze ujęcie | 500 do 20000 ms | 3000 |
| Najdłuższe ujęcie | 0 do 120000 ms | 0 (bez limitu) |
| Przewaga do zmiany | 0 do 0,5 | 0,15 |
| Zapowiedź przed zmianą | 0 do 5000 ms | 500 |
| Twój wybór sceny | 1000 do 60000 ms | 8000 |

Razem z narzędziami to 21 pól.

## Obrazy z kamer

- Jedno pobranie na kamerę: 320 pikseli, 4 razy na sekundę. Poza trybem auto raz na sekundę (Bridge i tak nie daje wtedy obrazu).
- Obraz 64 piksele do wykrywania zasłonięcia wtyczka robi sama z tego samego obrazu. Jedno zapytanie zamiast dwóch.
- Obraz o tym samym numerze (`X-Moonbase-Seq`) jest pomijany.
- Tylko adresy `http://127.0.0.1:`. Bez TLS, bez przekierowań, bez proxy.

## Z czego jest zbudowana

| Element | Do czego | Licencja |
| --- | --- | --- |
| Rust | cały program, bez środowiska asynchronicznego | |
| `serde`, `serde_json` | wiadomości JSON | MIT lub Apache-2.0 |
| `ureq` 3.6.0 | pobieranie obrazów | MIT lub Apache-2.0 |
| `ort` 2.0.0-rc.15 | połączenie z ONNX Runtime | MIT lub Apache-2.0 |
| ONNX Runtime 1.31.0 (Microsoft) | uruchamia model, ładowany w czasie działania | MIT |
| UltraFace RFB-320 (Linzaer) | model wykrywania twarzy, 1,3 MB | MIT |
| sama wtyczka | | MIT lub Apache-2.0 |

Pełne teksty licencji: `THIRD-PARTY-NOTICES.txt` i folder `models` w paczce.

## Układ kodu

| Plik | Zawartość |
| --- | --- |
| `manifest.json` | opis wtyczki i pól; z niego Studio rysuje formularz |
| `src/protocol.rs` | wiadomości; nieznane typy i klucze są ignorowane |
| `src/config.rs` | ustawienia |
| `src/stage.rs` | studio i sceny |
| `src/signal.rs` | sygnały i czas ich ważności |
| `src/tools/` | `speaker.rs`, `occlusion.rs`, `face.rs` |
| `src/rules.rs` | oceny i kary |
| `src/decide.rs` | wybór najlepszej sceny |
| `src/director.rs` | zapowiedzi, cięcia, czasy |
| `src/face_model.rs` | ładowanie i uruchamianie modelu |
| `src/main.rs`, `src/runtime/` | wątki: stdin, stdout, obrazy, model |
| `tests/` | manifest, udawany Bridge, prawdziwy model |
| `tools/`, `justfile`, `packaging/` | pobieranie, budowanie, paczki |

Logika nie używa zegara ani sieci: czas dostaje jako liczbę. Dzięki temu testy są szybkie i powtarzalne. Wyjątek: `face_model.rs` czyta pliki modelu.

## Budowanie, paczka, instalacja

```bash
just lint          # format i clippy
just test          # testy
just package       # Linux: dist/moonbase-podcast-0.1.0-linux-x86_64/ i .tar.gz
just package-win   # Windows (z WSL, przez cargo-xwin): folder i .zip
```

Paczka Windows ma około 8 MB (20 MB po rozpakowaniu), linuksowa około 13 MB (31 MB).

Instalacja:

1. Rozpakuj folder paczki do folderu realizatorów:
   - Windows: `%LOCALAPPDATA%\MoonBase\Bridge\directors\`
   - Linux: `~/.local/share/moonbase/bridge/directors/`
2. Odśwież listę wtyczek w Studio albo uruchom Bridge ponownie.
3. Wybierz "Realizator podcastowy" i włącz automat.

W studio ustaw: rodzaj kamer (zbliżenie, ogólne), osoby przy kamerach, osoby przy mikrofonach i sceny dostępne dla realizatora.

## Testowanie

| Test | Co sprawdza |
| --- | --- |
| testy jednostkowe | oceny (te same liczby co w dawnym realizatorze w Bridge), czasy, narzędzia |
| `tests/manifest.rs` | reguły manifestu; kod czyta dokładnie te pola, z tymi samymi domyślnymi |
| `tests/host.rs` | uruchomiony program z udawanym Bridge: mówcy, zakaz cięcia, Twój wybór, anulowanie, zasłonięcie, zmiana ustawień, koniec pracy |
| `just test-model <zdjęcie>` | model znajduje twarz i nie znajduje jej na szarym obrazie; program schodzi ze zbliżenia bez twarzy |

Sprawdzone 26.12.2026:

- Testy przeszły na Linuksie (WSL) i na Windows (ten sam komputer), także z prawdziwym modelem. Zdjęcie: Neil Armstrong (NASA, Wikimedia Commons).
- Jedno wykrywanie twarzy (mediana, jeden wątek): 8 ms na Linuksie, 8 do 18 ms na Windows w dwóch próbach. Ładowanie modelu: 50 do 150 ms.
- Manifest z obu paczek przeszedł sprawdzenie kodem Bridge z gałęzi wtyczek (stan z tego dnia).

## Znane ograniczenia i czego nie sprawdzono

Nie sprawdzono:

- współpracy z prawdziwym Bridge i Studio (testy udają Bridge),
- prawdziwych kamer i mikrofonów, więc progi mogą wymagać strojenia,
- zużycia procesora i pamięci całej wtyczki,
- komputera z Windows bez Visual C++ Redistributable,
- Linuksa innego niż Ubuntu 24.04 (program wymaga glibc 2.34 lub nowszego).

Ograniczenia:

- Nie ma wykrywania mowy. Mowa to poziom ponad progiem, więc kaszel, stuk i hałas też się liczą. Pomaga bramka szumów w kanale.
- Model widzi twarz na plakacie lub ekranie jak prawdziwą. Profil, maska i słabe światło mogą dać "brak twarzy".
- Gładka jasna ściana w kadrze może wyglądać jak zasłonięty obiektyw.
- Gdy wyłączysz wszystkie trzy narzędzia oceniające (mówi, ujęcie, priorytet), wtyczka nie tnie wcale.
- Kamera bez obrazu od Bridge nie dostaje kar.
- Zmiana mówcy bez pauzy idzie przez ujęcie ogólne (opis wyżej).
- Paczki nie są podpisane.
