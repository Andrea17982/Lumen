<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-it-dark.svg">
    <img src="docs/images/hero-it.svg" width="880" alt="lumen. L'ennesimo aggregatore di AI Subscriptions. Stavolta con stile e un'auto mode.">
  </picture>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/releases/latest"><strong>Download</strong></a> ·
    <a href="docs/README.md">Documentazione (EN)</a> ·
    <a href="README.md">English</a>
  </p>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml"><img src="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml/badge.svg" alt="Build e test"></a>
    <a href="https://github.com/Andrea17982/Lumen/releases"><img src="https://img.shields.io/github/v/release/Andrea17982/Lumen" alt="Ultima release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="Licenza MIT"></a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/conversation-dark.png">
  <img src="docs/images/conversation.png" alt="Lumen con un task concluso: la richiesta, i passaggi raccolti in una riga e la risposta con cosa è cambiato e cosa è stato verificato">
</picture>

Vi spiego subito perché è nato Lumen. Pago Claude, ChatGPT e un paio di altre cose, e mi ero stancato di decidere quale app aprire, quale configurare e come portare lo stesso progetto da una sessione all'altra quando puntualmente finivo i token. Non voglio scegliere per ogni task modello ed effort, centellinare i token e bruciare la quota in pochi minuti per del contesto non in cache. Lumen è quello che volevo al posto di tutto questo.

È gratuito, con licenza MIT, ed è ancora in alpha. Provatelo, fatene una fork, aprite Issues o mandate Pull Request: a voi la scelta!

## Cosa fa

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/auto-it-dark.svg">
  <img src="docs/images/auto-it.svg" width="880" alt="Auto sceglie agente, modello e ragionamento per ogni richiesta: Claude Code, Codex, Antigravity, OpenCode, Cursor, Factory Droid o Ollama">
</picture>

- **Sceglie l'agente al posto tuo, e impara i tuoi gusti.** Auto sceglie agente, modello e ragionamento fra quelli disponibili, te lo mostra prima di partire e impara da quelli che cambi. Se una quota finisce, un altro agente continua senza rifare quello che era già finito.
- **Si ferma quando deve.** Come le CLI native: sola lettura, modifiche con approvazione o pilota automatico.
- **Divide da solo i task grandi.** Con Auto in Massima qualità, Orchestra fa pianificare a un modello un lavoro grande e lo divide fra i tuoi agenti, anche da abbonamenti diversi, dopo che approvi il piano.
- **Una sola memoria di progetto.** Ogni agente legge le decisioni da `LUMEN.md`, al posto delle cartelle separate di Claude, Codex e compagnia.
- **Continua a lavorare in background**, dall'area di notifica se lo vuoi lì.
- **Mantiene leggibile l'output dei tool.** I log lunghi di build e test riusciti si riducono al segnale; fallimenti, formati macchina e il log completo in `.lumen/spill/` restano intatti.

### Misurato prima di entrare

| | |
| --- | --- |
| **Code Mode** | Raggruppa molte chiamate ai tool in uno script, sulla scia dell'approccio sperimentale di Anthropic. Automatico di default. |
| **Risposte essenziali** | Risposte brevi e modifiche minime, con regole condensate da [Chisle](https://github.com/JayPokale/Chisle). Attive per ogni agente tranne Codex. |
| **Output compatto dei comandi** | I comandi shell di Claude Code in Autopilota passano da [RTK](https://github.com/rtk-ai/rtk), incluso: circa il 15% di chiamate ai tool in meno, risposte sempre corrette. |
| **Browser [Moli](https://github.com/lexmount/moli)** | Il contenuto principale della pagina, dialoghi compresi, e dopo un clic solo ciò che è cambiato. |
| **Risultati MCP grandi** | Il JSON grande arriva al modello come proiezione breve, con il risultato completo a una lettura di distanza. |

Tutto insieme, su sei attività contro Lumen con ogni risparmio spento: **dal 18% al 35% di token in meno** su ciascuno dei quattro agenti, **circa il 30% di chiamate ai tool in meno** su Codex e OpenCode, e Claude Code ha risposto bene a **12 su 12** invece di 10 su 12. Provati e lasciati fuori: Code Mode per Codex, un pacchetto di review, la memoria ordinata per pertinenza, un diario delle riparazioni, [context-mode](https://github.com/mksglu/context-mode) e [Graphiti](https://github.com/getzep/graphiti). [Tutti i numeri](docs/validation.md#measured-changes).

<img src="docs/images/settings.png" alt="Impostazioni di Lumen con risposte essenziali e Code Mode">

## Download

**[Lumen 0.27.0](https://github.com/Andrea17982/Lumen/releases/tag/v0.27.0)** per Windows x64 (setup e portable), macOS universale e Linux x64 (Debian e Ubuntu), con i checksum SHA-256. Windows può mostrare un avviso perché i pacchetti non sono firmati. Per compilarlo dai sorgenti c'è la [guida di sviluppo](docs/development.md).

## Da sapere

Autopilota dà agli agenti un accesso ampio al computer e non è una sandbox. Ogni CLI fa il login da sé; Lumen conserva solo le chiavi API e il login annuale di Claude Code, nel portachiavi di sistema. [Validazione](docs/validation.md) · [Sicurezza](SECURITY.md)

## Come è fatto

Codice, test e documentazione li scrive Claude Code sotto la mia direzione; le decisioni di prodotto sono mie. È una dichiarazione, non un audit di sicurezza.

Grazie a **Theo / pingdotgg, T3 Tools Inc. e ai contributor di T3 Code**: Lumen adatta parti del design di T3 Code ([fonti e modifiche](src-tauri/resources/legal/t3code/ADAPTATIONS.md)). Grazie anche a **Jay Pokale** per [Chisle](https://github.com/JayPokale/Chisle), agli **autori di [RTK](https://github.com/rtk-ai/rtk)**, la cui edizione Apache-2.0 è inclusa, e a **[Moli](https://github.com/lexmount/moli)**, il browser incluso. [Licenze](THIRD_PARTY_NOTICES.md). Ciò non implica alcun endorsement.

Bug e idee nelle [Issues](https://github.com/Andrea17982/Lumen/issues). Se vuoi sostenerlo c'è [PayPal](https://www.paypal.com/cgi-bin/webscr?cmd=_donations&business=andreanastrobusiness1999%40gmail.com&currency_code=EUR&item_name=Support%20Lumen); non sblocca nulla. — Andrea

<sub>MIT © 2026 Andrea17982. Non affiliato con Anthropic, OpenAI, Google o con gli altri provider citati.</sub>
