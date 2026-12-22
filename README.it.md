<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-it-dark.svg">
    <img src="docs/images/hero-it.svg" width="880" alt="lumen. L'ennesimo aggregatore di AI Subscriptions. Stavolta con stile e un'auto mode.">
  </picture>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.5"><strong>Scarica la beta 1.0</strong></a> ·
    <a href="https://andrea17982.github.io/Lumen/">Sito</a> ·
    <a href="docs/README.md">Documentazione (EN)</a> ·
    <a href="README.md">English</a>
  </p>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml"><img src="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml/badge.svg" alt="Build e test"></a>
    <a href="https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.5"><img src="https://img.shields.io/badge/versione-1.0.0--beta.5-orange" alt="Versione 1.0.0-beta.5"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/licenza-MIT-blue" alt="Licenza MIT"></a>
  </p>
  <p><strong>Beta pubblica 1.0 · Core gratuito con licenza MIT · Lumen Pro predisposto, non ancora in vendita</strong></p>
  <a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc" title="Guarda la demo di Lumen di 90 secondi su YouTube">
    <img src="docs/images/demo-video.jpg" width="880" alt="Video demo di Lumen: One prompt. Every agent you already pay for. Claude Code, Codex, Antigravity e OpenCode attorno al composer">
  </a>
  <p><a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc"><strong>▶ Guarda la demo di 90 secondi su YouTube</strong></a> · <a href="https://www.youtube.com/shorts/EZxHwSh4i3E">Short di 45 secondi</a></p>
</div>

**Lumen è un'app desktop locale che mette a lavorare insieme i tuoi agenti di programmazione AI.** Paghi già Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid o Ollama: Lumen dà loro un progetto, una memoria e un unico posto di lavoro, e aggiunge le API ufficiali Anthropic, OpenAI e Google quando le vuoi. Auto sceglie agente, modello e ragionamento per ogni richiesta, continua quando un abbonamento finisce e tiene recuperabile il lavoro grande.

**Lumen 1.0 è in beta pubblica** (`1.0.0-beta.5`). È una release vera, con changelog completo e installer, ma è ancora software beta: tieni i backup e segnala i bug. Il core è gratuito con licenza MIT. **Lumen Pro è integrato e visibile, ma in questa beta non c'è modo di acquistarlo**: il negozio aprirà più avanti (10 €/anno o 19 € una tantum, 4 PC); prezzi, termini legali e schermata di attivazione sono già pronti.

> Lumen è un progetto indipendente. **Non è affiliato, approvato o sponsorizzato da Anthropic, OpenAI, Google, Cursor, Factory o da altri provider citati.** Claude, Claude Code, ChatGPT, Codex, Gemini, Antigravity, OpenCode, Cursor e Factory Droid sono marchi dei rispettivi proprietari.

**Novità della beta 5.** Trasforma una issue GitHub o Linear in una [bozza di task](docs/product.md#turn-an-issue-into-a-task) e affianca alle note del progetto quelle di una [singola cartella](docs/product.md#memory-recipes-recurring-tasks). Se lo stesso controllo continua a fallire, Auto può aumentare una volta il ragionamento o passare a un modello più capace, [se lo attivi](docs/providers.md#automatic-corrections). Il compositore elenca le versioni esatte di Claude.

**[Lumen Intelligence](docs/providers.md#lumen-intelligence).** Auto confronta i modelli disponibili nell’account scelto usando i risultati locali per tipo di lavoro. Per esempio, un nuovo modello può occuparsi delle modifiche mentre le revisioni restano al precedente. In **Impostazioni → Generali → Lumen Intelligence** trovi le proposte e le esclusioni. Puoi attivare i prezzi online, i benchmark esterni, le prove sintetiche e il cambio di modello API alle tariffe pubbliche.

## Tre motivi per usare Lumen

1. **Un prompt, tutti gli agenti.** Auto sceglie agente, modello e ragionamento disponibili per ogni richiesta, mostra la scelta prima di partire e impara dalle scelte che modifichi. Quando una quota finisce, un altro agente riprende da dove era rimasto.
2. **Il lavoro grande è verificato e recuperabile.** Con Massima qualità, Orchestra pianifica un lavoro grande e lo divide fra i tuoi agenti, anche su abbonamenti diversi. I check girano dopo le modifiche, gli errori tornano allo scrittore, e checkpoint, worktree e registro audit rendono recuperabili Stop, quota esaurita, crash e passaggi di consegne — senza mai ripetere azioni osservate.
3. **Locale, privato, tuo.** Progetti, conversazioni e chiavi restano sul tuo computer. Non ci sono cloud Lumen, telemetria né proxy di inferenza: ogni CLI conserva il proprio login, le chiavi API e l'accesso annuale di Claude Code stanno nel portachiavi del sistema operativo, e Moli naviga in locale.

In più: una sola memoria di progetto in `LUMEN.md` con note facoltative per cartella, importazione di issue da GitHub e Linear, profili Sola lettura / Modifiche file / Chiedi prima / Autopilota, worker paralleli e Pubblica PR, output dei comandi compatto (RTK per Claude Code), Code Mode, browser Moli, task ricorrenti e verifiche.

## Gratuito vs Pro

| | Gratuito | Pro |
| --- | --- | --- |
| Core Lumen: agenti, routing Auto, Orchestra, memoria, check, worktree, Moli, Code Mode | Sì | Sì |
| Ricerca in tutte le chat e i progetti | — | Sì |
| Storico di uso e quota per account, agente e progetto | — | Sì |
| Esportazione di conversazioni e progetti in Markdown e PDF | — | Sì |
| Controllo remoto su LAN/VPN privata (PWA TLS, accesso controllato) | — | Sì |
| Licenza | MIT, gratuito | **10 €/anno** o **19 € una tantum**, fino a 4 PC |

Le funzioni Pro sono autorizzate localmente dal daemon con una chiave verificata su Polar (Merchant of Record) e coperte da [EULA](docs/legal/eula.it.md), [Informativa privacy](docs/legal/privacy.it.md) e [Politica di rimborso](docs/legal/refund.it.md) (anche in [English](docs/legal/eula.md)). **In questa beta 1.0 Pro non è in vendita e non c'è alcun link di acquisto**: l'app mostra la schermata beta e rifiuta l'attivazione con "non ancora in vendita". Prezzi e termini sono pronti per l'apertura delle vendite.

## Installazione

**[Lumen 1.0.0-beta.5](https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.5)** — changelog completo in [docs/release-notes/1.0.0-beta.5.md](docs/release-notes/1.0.0-beta.5.md).

- **Windows x64 (primario):** `Lumen_1.0.0-beta.5_x64-setup.exe` (NSIS, utente corrente) o ZIP portabile. Windows può mostrare un avviso perché i pacchetti non sono firmati.
- **macOS (solo Apple silicon):** `Lumen_1.0.0-beta.5_macos-arm64.dmg`. I Mac Intel non sono più supportati.
- **Linux x64:** `Lumen_1.0.0-beta.5_linux-amd64.deb` (Debian/Ubuntu).
- Confronta i download con `SHA256SUMS.txt` negli allegati della release. Per compilare dai sorgenti c'è la [guida di sviluppo](docs/development.md).

Installa le CLI ufficiali che usi (Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid, Ollama) e accedi da Lumen o dal loro terminale. **Fai un backup della cartella dati di Lumen prima di aggiornare la beta.** Il software beta può cambiare o rompersi; le correzioni arrivano con aggiornamenti firmati quando disponibili, altrimenti scarica la release successiva.

## Da sapere

Autopilota dà agli agenti un accesso ampio al computer e non è una sandbox del sistema operativo. Leggi [Sicurezza](SECURITY.md) e [Validazione e limiti noti](docs/validation.md). Lumen non vede credenziali dei provider oltre al portachiavi del sistema operativo e non fa da proxy di rete; l'[Informativa privacy](docs/legal/privacy.it.md) elenca le richieste di rete esatte di Lumen (licenza, aggiornamenti, pagine Moli e i provider che scegli).

## Come è fatto

Uso Claude Code e Codex per sviluppare Lumen, scrivere i test e curare la documentazione. Gestisco gli account e decido le funzionalità e i rilasci. È una dichiarazione, non un audit di sicurezza. Bug e idee: [Issues](https://github.com/Andrea17982/Lumen/issues). Se vuoi sostenere lo sviluppo c'è [PayPal](https://www.paypal.com/cgi-bin/webscr?cmd=_donations&business=andreanastrobusiness1999%40gmail.com&currency_code=EUR&item_name=Support%20Lumen); non sblocca Pro né altro.

Grazie a **Theo / pingdotgg, T3 Tools Inc. e ai contributor di T3 Code**: Lumen adatta parti del design di T3 Code ([fonti e modifiche](src-tauri/resources/legal/t3code/ADAPTATIONS.md)). Grazie anche a **Jay Pokale** per [Chisle](https://github.com/JayPokale/Chisle), agli **autori di [RTK](https://github.com/rtk-ai/rtk)**, la cui edizione Apache-2.0 è inclusa, e a **[Moli](https://github.com/lexmount/moli)**, il browser incluso. [Licenze](THIRD_PARTY_NOTICES.md). Ciò non implica alcun endorsement.

<sub>MIT © 2026 Andrea17982. Lumen non è affiliato con Anthropic, OpenAI, Google o con gli altri provider citati.</sub>
