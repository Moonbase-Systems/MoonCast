# Realizator podcastowy: jak to działa

Wtyczka `moonbase.podcast`, wersja 0.2.1, API wtyczek 1.

## Co robi

- Decyduje, która scena jest na Programie i kiedy następuje zmiana.
- Pokazuje osobę, która mówi. W ciszy i przy rozmowie pokazuje ujęcie ogólne.
- Schodzi z kamery z zasłoniętym obiektywem.
- Schodzi ze zbliżenia, na którym nie widać twarzy.
- Zapowiada zmianę, zanim ją zrobi. Zapowiedź możesz anulować. Zapowiada dopiero scenę, która prowadzi od chwili (domyślnie 500 ms).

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
< {"type":"next","id":"n-1","sceneId":"s-anna","inMs":1000,"reason":{"code":"speaker","personId":"anna","cameraId":"cam-anna"}}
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

Mierzy: poziom RMS mikrofonów z przypisaną osobą, po suwaku i wyciszeniu miksera. Uwaga: dla mikrofonu mono z panoramą na środku miernik Bridge pokazuje o 3 dB mniej, niż ma sam sygnał. Progi odnoszą się do tego, co pokazuje Bridge.

Każdy odczyt (około 15 na sekundę) przechodzi trzy kroki.

**1. Czy to głos.** Mikrofon słyszy głos swojej osoby, gdy:

- ma co najmniej próg mowy (domyślnie -40 dB), i
- jest cichszy od najgłośniejszego mikrofonu najwyżej o `Przesłuch` (domyślnie 10 dB). Cichszy słyszy tylko cudzy głos.

**2. Czy ta osoba mówi.** Potrzeba `Czas do uznania mowy` (domyślnie 300 ms) głosu bez długiej przerwy. Przerwa do 300 ms (oddech między słowami) nie zaczyna liczenia od nowa. Pojedyncze sylaby, stuknięcia i chwilowy przesłuch nie wystarczają.

**3. Kto ma głos.** To decyduje, kto liczy się jako mówiący:

- Gdy nikt nie ma głosu, dostaje go ten, kto mówi (dwie osoby zaczynające razem liczą się obie).
- Kto ma głos, zachowuje go, dopóki mówi. Druga osoba, która się wtrąca ("mhm", "tak, ale"), nie jest liczona.
- Gdy druga osoba mówi razem z pierwszą przez `Rozmowa naraz` (domyślnie 1500 ms), liczą się obie: to rozmowa i ujęcie ogólne.
- Gdy ten, kto ma głos, przerwie na ponad 300 ms, a ktoś inny mówi, głos przechodzi od razu, bez ujęcia ogólnego.
- Gdy nikt nie mówi, osoba liczy się jeszcze przez czas podtrzymania (domyślnie 1000 ms). Potem jest cisza.

`Rozmowa naraz` = 0 wyłącza tę zasadę: liczy się każdy, kto mówił w czasie podtrzymania (jak w wersji 0.1.0).

| Sytuacja | Wartość dla sceny |
| --- | --- |
| nikt nie mówi albo scena bez osób | 0,5 |
| scena nie pokazuje nikogo z mówiących | 0 |
| scena pokazuje mówiących | 0,5 + 0,5 × (pokazani / mówiący) |

Ustawiasz: włączone, waga, próg mowy (-60 do 0 dB), podtrzymanie (0 do 5000 ms), przesłuch (3 do 30 dB), czas do uznania mowy (0 do 1000 ms), rozmowa naraz (0 do 5000 ms).

Sygnały: `speaking` (liczy się jako mówiący, po wszystkich trzech krokach) i `audio_level` (surowy poziom: -60 dB to 0, 0 dB to 1).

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
2. Cięcie nie może być wcześniej niż: chwila, od której ta scena prowadzi + `Zapowiedź przed zmianą` (1000 ms), ostatnia zmiana Programu + najkrótsze ujęcie (3000 ms), koniec blokady po Twoim wyborze.
3. Gdy scena prowadzi już przez `Pewność przed zapowiedzią` (500 ms), wysyła `next` z czasem `inMs` do cięcia. Nie wcześniej niż na 500 ms (zapowiedź minus pewność) przed cięciem.
4. Cały czas sprawdza, czy scena dalej prowadzi. Jeśli nie, wycofuje zapowiedź i liczy od nowa.
5. Gdy czas minie, wysyła `cut`.

Przy domyślnych ustawieniach widzisz więc odliczanie od 500 ms, a zmiana następuje po 1000 ms prowadzenia, jak w 0.2.0. Także po Twoim wyborze sceny odliczanie pojawia się tuż przed cięciem, a nie przez całe 8 s.

`Pewność przed zapowiedzią` = 0 działa jak w 0.2.0: zapowiedź od razu. Wartość równa zapowiedzi albo większa: cięcie bez zapowiedzi (większa liczy się jak równa). Przy zapowiedzi ustawionej na 0 i minionym najkrótszym ujęciu cięcie następuje od razu, bez `next`.

### Pewność przed zapowiedzią: co wybrać

Krótki dźwięk albo wtrącka potrafi na chwilę dać prowadzenie innej scenie. Gdy wtyczka zapowiada ją od razu, pole „Następna” miga. Czekanie nie zmienia cięć (te same czasy i te same sceny), skraca tylko czas na anulowanie.

Średnie z 5 przebiegów, zapowiedź 1000 ms:

| Pewność | Czas na anulowanie | 3 min: zapowiedzi / bez cięcia (z 19 cięciami) | 14 min: zapowiedzi / bez cięcia (ze 104 cięciami) |
| --- | --- | --- | --- |
| 0 (jak 0.2.0) | 1000 ms | 43 / 23 | 227 / 123 |
| **500 (domyślnie)** | 500 ms | 29 / 10 | 150 / 46 |
| 700 | 300 ms | 25 / 7 | 128 / 24 |

Domyślnie 500 ms: mniej fałszywych zapowiedzi ponad dwa razy, a pół sekundy na anulowanie jeszcze zostaje. Uwaga: fałszywa zapowiedź, która mimo to się pojawi, znika teraz najpóźniej po 500 ms, więc nadal wygląda jak mignięcie; jest ich po prostu mniej. 300 ms to za mało na kliknięcie. Jeśli ważniejsze jest anulowanie, ustaw 0 albo wydłuż `Zapowiedź przed zmianą` (ale dłuższa zapowiedź pogarsza wyniki: przy 1500 ms zbliżenie mówcy spada z 81 do 79% i z 75 do 73%).

### Równe oceny

Gdy kilka scen ma tę samą ocenę, wygrywa ta, która pokazuje więcej osób, potem ta z wyższym średnim priorytetem kamer, potem wcześniejsza na liście. Dzięki temu w ciszy na Program trafia ujęcie ogólne ze wszystkimi, a nie ujęcie części stołu.

### Dlaczego zapowiedź 1000 ms

Na obu nagraniach testowych daje mniej cięć i więcej zbliżeń mówcy niż 500 ms (tabele niżej), a Ty masz czas na anulowanie (od 0.2.1 pół sekundy, patrz wyżej). Krótkie dźwięki odsiewa wcześniej czas do uznania mowy.

### Przykład z liczbami

Trzy sceny: Anna (zbliżenie, priorytet 4), Marek (zbliżenie, priorytet 4), Ogólne (priorytet 3). Domyślne wagi 5, 3, 1.

Mówi Anna:

| Scena | mówi | ujęcie | priorytet | ocena |
| --- | --- | --- | --- | --- |
| Anna | 1 | 1 | 0,75 | (5 + 3 + 0,75) / 9 = 0,97 |
| Ogólne | 1 | 0 | 0,5 | (5 + 0 + 0,5) / 9 = 0,61 |
| Marek | 0 | 0 | 0,75 | 0,75 / 9 = 0,08 |

Na Programie jest Ogólne. Anna prowadzi o 0,36, więcej niż 0,15. Po 500 ms wtyczka zapowiada scenę Anny, a po kolejnych 500 ms tnie.

Cisza: Ogólne 0,67, zbliżenia 0,36. Po najkrótszym ujęciu wraca ujęcie ogólne.

Twarz Anny znika (waga 3): jej scena ma 0,97 × 0,4 = 0,39. Ogólne prowadzi o 0,22, więc wtyczka schodzi.

Obiektyw Anny zasłonięty (waga 5): jej scena ma 0.

### Zmiana mówcy

Marek zaczyna w chwili, gdy Anna kończy. Przez pierwsze 300 ms Anna nadal ma głos (to może być oddech). Potem głos przechodzi na Marka: wtyczka zapowiada jego zbliżenie i tnie po zapowiedzi, nie wcześniej niż po najkrótszym ujęciu. Ujęcie ogólne pojawia się, gdy mówią naraz dłużej niż `Rozmowa naraz`, albo w ciszy.

### Ile trwa reakcja

Przy domyślnych ustawieniach, gdy najkrótsze ujęcie już minęło:

| Zdarzenie | Około |
| --- | --- |
| ktoś zaczyna mówić (po ciszy albo po kimś) | 1,3 s |
| zasłonięty obiektyw | 2 do 2,5 s |
| brak twarzy | 3 do 3,5 s |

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
| Zapowiedź przed zmianą | 0 do 5000 ms | 1000 |
| Pewność przed zapowiedzią | 0 do 5000 ms | 500 |
| Twój wybór sceny | 1000 do 60000 ms | 8000 |

Razem z narzędziami to 25 pól.

## Strojenie na nagraniu

Narzędzie `examples/evaluate.rs` przepuszcza paczkę symulacji przez realizator bez Bridge i w kilka sekund mówi, co trafiłoby na Program. Czas jest wirtualny, poziomy liczone jak w Bridge, każde cięcie przyjęte. Bez `--pictures` obrazów nie ma, więc zasłonięcie i twarz nie działają.

Z `--pictures` narzędzie dekoduje przez `ffmpeg` obrazy pierwszych 6 kamer (tyle daje Bridge) i podaje je wtyczce jak w pracy; twarz wymaga `MOONBASE_FACE_DIR` z modelami. `--events` wypisuje, kiedy kamera została uznana za zasłoniętą lub bez twarzy i co stało się z każdą zapowiedzią. Na paczce z zakłóceniami dało te same cięcia „zasłonięty obiektyw” i „brak twarzy” co prawdziwy Bridge, z czasami różnymi o około sekundę.

```bash
cargo run --release --example evaluate -- ../symulacje/ami-IS1009a-3min --phases 5
cargo run --release --example evaluate -- ../symulacje/ami-IS1009a-3min --set speaker.overlapMs=500
MOONBASE_FACE_DIR=$PWD/.cache/models/linux-x86_64 \
    cargo run --release --example evaluate -- ../symulacje/ami-IS1009a-3min-zaklocenia --pictures --events
```

`--set klucz=wartość` zmienia ustawienie, `--json` daje wynik dla skryptów, `--trace 19-28` pokazuje poziomy i mówiących odczyt po odczycie, `--phases 5` uśrednia pięć przebiegów z przesuniętymi odczytami.

Sprawdzenie narzędzia (na wersji 0.1.0): po podaniu mu poziomów zapisanych z prawdziwego przebiegu z Bridge dało te same 32 cięcia i te same czasy na scenach. Z samych plików WAV wychodziły 34 cięcia i mówca na Programie przez 93% czasu (zbliżenie 38%, ogólne 55%), wobec 94% (30% i 64%) w prawdziwym przebiegu. Różnica bierze się głównie z chwil odczytu (tamta wersja migotała i była na nie bardzo wrażliwa), a po części z definicji (cięcia z prawdziwego przebiegu mierzone tym narzędziem: 96%, 33%, 63%).

**Definicje.** "Jeden mikrofon wyraźnie dominuje": w oknie 500 ms ma co najmniej -35 dB i o 10 dB więcej niż każdy inny. "Zmiana mówcy": ktoś dominuje przez 1 s i nikt inny w tym czasie.

### Wyniki

Średnie z 5 przebiegów. Ustawienia mówcy dobrano na 3 minutach, 14 minut to sprawdzian (zawiera te 3 minuty, więc nie jest w pełni niezależny). Cztery kolumny z procentami to udział czasu, w którym jeden mikrofon dominuje: "mówca" = zbliżenie + ogólne z nim, "kto inny" = reszta. Wiersze poniżej domyślnych zmieniają jedną rzecz.

**3 minuty**

| Ustawienia | Cięć | Mediana ujęcia | Zbliżenie mówcy | Ogólne z mówcą | Mówca na Programie | Kto inny | Opóźnienie | Zmian bez zbliżenia |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0.1.0 | 34 | 4,0 s | 38% | 55% | 93% | 7% | 4,6 s | 3,8 z 13 |
| **0.2.0 i 0.2.1 domyślne** | 19 | 6,8 s | **81%** | 4% | **86%** | 14% | 1,3 s | 1 z 13 |
| Rozmowa naraz 0 | 32 | 4,5 s | 61% | 29% | 90% | 10% | 2,9 s | 2 z 13 |
| Rozmowa naraz 500 | 27 | 4,5 s | 70% | 20% | 90% | 10% | 2,3 s | 1,2 z 13 |
| Zapowiedź 500 | 29 | 4,8 s | 76% | 8% | 83% | 17% | 1,3 s | 1 z 13 |
| Najkrótsze ujęcie 2000 | 19 | 7,1 s | 83% | 3% | 86% | 14% | 1,3 s | 1 z 13 |

**14 minut**

| Ustawienia | Cięć | Mediana ujęcia | Zbliżenie mówcy | Ogólne z mówcą | Mówca na Programie | Kto inny | Opóźnienie | Zmian bez zbliżenia |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0.1.0 | 172 | 3,6 s | 40% | 51% | 91% | 9% | 3,2 s | 11,2 z 43 |
| **0.2.0 i 0.2.1 domyślne** | 104 | 4,7 s | **75%** | 9% | **84%** | 16% | 1,9 s | 1,6 z 43 |
| Rozmowa naraz 0 | 130 | 4,4 s | 60% | 29% | 89% | 11% | 2,7 s | 4,8 z 43 |
| Rozmowa naraz 500 | 116 | 4,4 s | 68% | 19% | 88% | 12% | 2,3 s | 2,8 z 43 |
| Zapowiedź 500 | 143 | 3,6 s | 69% | 15% | 84% | 16% | 1,8 s | 1,8 z 43 |
| Najkrótsze ujęcie 2000 | 114 | 4,0 s | 77% | 8% | 86% | 14% | 1,7 s | 1 z 43 |

**Coś za coś.** Stara wersja częściej miała mówcę w kadrze (ujęcie ogólne obejmuje wszystkich). Nowa częściej pokazuje go z bliska i mniej skacze, ale przy zmianie mówcy zostaje na poprzedniej osobie, aż nowa zostanie uznana i minie najkrótsze ujęcie. Część czasu "kto inny" to krótkie wtrącki, których celowo nie śledzi. Jeśli wolisz mieć mówcę zawsze w kadrze, ustaw `Rozmowa naraz` na 500 albo 0.

### Dlaczego takie wartości domyślne

- **Przesłuch 10 dB** (dawniej stałe 12): mikrofon blisko ust słyszy sąsiada zwykle o ponad 10 dB ciszej, a dwie osoby mówiące naraz rzadko różnią się bardziej. Na tych nagraniach 8, 10 i 12 dają prawie to samo.
- **Czas do uznania mowy 300 ms**: więcej niż jedna sylaba albo stuknięcie, mniej niż krótkie zdanie. 200 do 400 ms dają prawie to samo.
- **Rozmowa naraz 1500 ms**: dłużej niż "mhm" i "no tak", krócej niż prawdziwa wymiana zdań. Od 1500 do 3000 ms wynik prawie się nie zmienia.
- **Zapowiedź 1000 ms**: mniej cięć, więcej zbliżeń, czas na anulowanie.
- **Pewność przed zapowiedzią 500 ms** (nowe w 0.2.1): ponad dwa razy mniej zapowiedzi bez cięcia, cięcia bez zmian (tabela wyżej).
- **Próg mowy -40 dB** bez zmian.

To nagranie to spotkanie ze słuchawkami, nie podcast. W swoim pokoju sprawdź przede wszystkim próg i przesłuch.

### Co ruszyć

| Objaw | Ruch |
| --- | --- |
| Za często ujęcie ogólne | zwiększ `Rozmowa naraz` (2500); zmniejsz `Przesłuch` (8) |
| Ogólne nie pojawia się, choć rozmawiają, albo mówcy często nie ma w kadrze | zmniejsz `Rozmowa naraz` (500); zwiększ `Przesłuch` (15) |
| Za wolno reaguje | zmniejsz `Zapowiedź przed zmianą` (500; wtedy też `Pewność przed zapowiedzią` na 200, żeby została zapowiedź), potem `Najkrótsze ujęcie` (2000) i `Czas do uznania mowy` (200) |
| Za dużo skacze | zwiększ `Najkrótsze ujęcie` (4000), potem `Zapowiedź przed zmianą` (1500) |
| Pole „Następna” miga zapowiedziami, które znikają | zwiększ `Pewność przed zapowiedzią` (700) |
| Za mało czasu na anulowanie | zmniejsz `Pewność przed zapowiedzią` (200 albo 0) |
| Cięcia na osobę, która milczy | zmniejsz `Przesłuch` (8) albo podnieś `Próg mowy` (o 3 do 5 dB); włącz bramkę szumów w kanale |
| Cicha osoba nie jest zauważana | obniż `Próg mowy` (-45) albo podgłośnij jej kanał; zwiększ `Przesłuch` |

Próg ustaw tak, żeby w "Mowa" na tablicy nic się nie świeciło, gdy wszyscy milczą.

## Próba z zakłóconymi kamerami

Paczka `symulacje/ami-IS1009a-3min-zaklocenia` to trzyminutówka z zepsutymi zbliżeniami (rozkład w jej `OPIS.md`). Prawdziwy Bridge z wtyczką, 180 s, Linux w WSL, 27.12.2026, wersja 0.2.1:

| Zakłócenie (od-do w s) | Sygnał po | Cięcie po | Dokąd i z jakim powodem | Potem |
| --- | --- | --- | --- | --- |
| dłoń na zbliżeniu 2 (6-26) | 1,1 s | 2,1 s | ogólne 3, „zasłonięty obiektyw” | sygnał znika 2,4 s po końcu; powrót, gdy osoba 2 znów mówi |
| stop-klatka na zbliżeniu 4 (36-56) | brak | brak | Program zachowuje się jak na czystej paczce | |
| czarne zbliżenie 1 (94-114) | 1,2 s | 2,7 s (czekał na najkrótsze ujęcie) | ogólne 3, „zasłonięty obiektyw” | znika po 2,2 s; powrót na osobę 1 |
| regał zamiast osoby 3 (114,5-132) | 2,5 s | nie było go na Programie | gdy osoba 3 mówi, idzie ogólne 3 zamiast jej zbliżenia | znika po 0,8 s |
| tułów zamiast osoby 4 (133-149) | 4,5 s | 5,3 s | ogólne 3, „brak twarzy” | znika po 0,8 s; osoba 4 już nie mówiła, więc bez powrotu |
| ściana zamiast osoby 1 (154-174) | 2,5 s | 3,5 s | ogólne 3, „brak twarzy” | znika po 1,5 s; powrót na osobę 1 |

Na czystej paczce pod prawdziwym Bridge: 17 cięć i 32 zapowiedzi, z czego 15 bez cięcia. Na paczce z zakłóceniami wersja 0.2.0 miała 24 zapowiedzi bez cięcia (z 47), a 0.2.1 ma 11 (z 33).

Na czystej paczce nie było ani jednego „brak twarzy” ani „zasłonięty obiektyw”. Na czystych 14 minutach (narzędzie z `--pictures`) takie sygnały pojawiały się, gdy na obrazie naprawdę nie było twarzy (osoba wyszła z kadru albo mocno się pochyliła) i raz, gdy kamera oddawała jednolity niebieski obraz.

Stop-klatka z twarzą celowo nic nie robi: to ani zasłonięcie, ani brak twarzy, a API 1 nie ma na nią sygnału.

Częściowo widoczna twarz (broda, usta) może wystarczyć modelowi: przy przycięciu do tułowia reakcja trwała 5 s zamiast 3, bo osoba chwilami się pochylała.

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
| `examples/evaluate.rs` | ocena realizatora na nagraniu (narzędzie dla programisty, nie ma go w paczce) |
| `tools/`, `justfile`, `packaging/` | pobieranie, budowanie, paczki |

Logika nie używa zegara ani sieci: czas dostaje jako liczbę. Dzięki temu testy są szybkie i powtarzalne. Wyjątek: `face_model.rs` czyta pliki modelu.

## Budowanie, paczka, instalacja

```bash
just lint          # format i clippy
just test          # testy
just package       # Linux: dist/moonbase-podcast-0.2.1-linux-x86_64/ i .tar.gz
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

Wersja 0.2.1, sprawdzona 27.12.2026: testy jednostkowe, manifestu i z udawanym Bridge oraz testy z modelem twarzy na Linuksie (WSL); testy z udawanym Bridge na programach z obu paczek (program Windows uruchomiony z WSL na tym samym komputerze, bez modelu twarzy); próba pod prawdziwym Bridge na Linuksie (wyżej).

## Znane ograniczenia i czego nie sprawdzono

Nie sprawdzono:

- wersji 0.2.1 pod prawdziwym Bridge na Windows i z kartą graficzną (próby były w WSL, obraz rysował procesor),
- czy model znajduje prawdziwą twarz w wersji 0.2.1 na Windows (w testach z udawanym Bridge model z paczki Windows się załadował i zgłosił brak twarzy na obrazie testowym),
- kamery zasłoniętej prawdziwą dłonią (zakłócenia zrobiono w nagraniu),
- prawdziwych kamer, mikrofonów podcastowych ani prawdziwego pokoju: progi dobrano na jednym nagraniu spotkania ze słuchawkami,
- zużycia procesora i pamięci całej wtyczki,
- komputera z Windows bez Visual C++ Redistributable,
- Linuksa innego niż Ubuntu 24.04 (program wymaga glibc 2.34 lub nowszego).

Ograniczenia:

- Nie ma wykrywania mowy. Mowa to poziom ponad progiem, więc kaszel, stuk i hałas też się liczą. Pomaga bramka szumów w kanale.
- Model widzi twarz na plakacie lub ekranie jak prawdziwą. Profil, maska i słabe światło mogą dać "brak twarzy".
- Gładka jasna ściana w kadrze może wyglądać jak zasłonięty obiektyw.
- Gdy wyłączysz wszystkie trzy narzędzia oceniające (mówi, ujęcie, priorytet), wtyczka nie tnie wcale.
- Kamera bez obrazu od Bridge nie dostaje kar.
- Krótka wtrącka (poniżej `Rozmowa naraz`) nie zmienia ujęcia, także gdy jest ważna.
- Jeśli przesłuch jest mniejszy niż `Przesłuch`, mikrofon poprzedniej osoby "mówi" cudzym głosem i zmiana się opóźnia.
- Paczki nie są podpisane.
