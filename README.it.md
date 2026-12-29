<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/title-dark.svg">
    <img src="docs/readme/title.svg" width="880" alt="Lumen">
  </picture>
  <p><a href="https://github.com/Andrea17982/Lumen/releases/latest">Scarica la beta</a> · <a href="https://andrea17982.github.io/Lumen/">Sito</a> · <a href="docs/README.md">Guide</a> · <a href="README.md">English</a></p>
</div>

**Lumen** è un’app desktop per lavorare sullo stesso progetto con più agenti di programmazione. Puoi chiedere una revisione a Claude Code, modificare il codice con Codex e controllare le differenze nella stessa conversazione. Scegli tu l’agente oppure lascia che Auto proponga un modello e un livello di ragionamento.

<p align="center">
  <a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc"><img src="docs/images/demo-video.jpg" width="880" alt="Guarda la demo di Lumen su YouTube"></a>
</p>

[Guarda la demo di 90 secondi](https://www.youtube.com/watch?v=Wvwkt5OkNfc) · [Compila dai sorgenti](docs/development.md) · [Limiti noti](docs/validation.md)

## Primi passi

1. [Scarica la beta](https://github.com/Andrea17982/Lumen/releases/latest) per Windows x64, macOS su Apple silicon o Linux x64 (Debian e Ubuntu).
2. Apri un repository. In **Impostazioni → Account**, collega una CLI, aggiungi una chiave API o scegli un modello già installato in Ollama.
3. Inizia in **Sola lettura** con una domanda che puoi verificare nel progetto.

> Dove salva le mie preferenze l’app? Mostrami il codice che le scrive e il test che verifica il salvataggio. Se manca il test, segnalamelo.

Passa a **Chiedi prima** per autorizzare le azioni durante il lavoro. Scrivi in `LUMEN.md` il comando per eseguire i test e le convenzioni del progetto. Gli agenti li ritroveranno nelle conversazioni successive.

## Lavorare con gli agenti

| Obiettivo | Come fare |
| --- | --- |
| Scegliere un modello | Seleziona un account nella barra del messaggio, poi il modello e, se disponibile, il livello di ragionamento. |
| Gestire la quota | Auto valuta la difficoltà del compito e la quota disponibile. Quando Claude e ChatGPT sono indisponibili, può usare OpenCode o UnleashedAPI. Puoi impostare **Solo per le emergenze** per ciascun provider. |
| Partire da una segnalazione | Apri **Altre azioni → Importa issue**. Controlla l’anteprima di un massimo di cinque issue GitHub o Linear prima di aggiungerle alla bozza. |
| Dividere una modifica complessa | Con **Massima qualità**, Auto può assegnare un worktree Git a ogni agente di [Orchestra](docs/product.md) e verificare il risultato dopo l’integrazione. |

I [provider supportati](docs/providers.md) includono Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid, Ollama, UnleashedAPI e le API di Anthropic, OpenAI e Google. Permessi e strumenti disponibili dipendono dal provider.

## Dati e permessi

Lumen salva le conversazioni in locale. Il provider scelto riceve il contesto necessario per la richiesta. Si applicano i limiti del piano o le tariffe API del provider. **Autopilot** concede ampio accesso al computer. Leggi la [guida alla sicurezza](SECURITY.md) prima di attivarlo.

Prima di aggiornare, fai una copia dei dati. Le [note di rilascio](docs/release-notes/README.md) descrivono le novità e l’installazione. La [versione base](LICENSE) è gratuita con licenza MIT. Pro è visibile nella beta e non è ancora in vendita.

[Crediti](THIRD_PARTY_NOTICES.md) · [Adattamenti di T3 Code](src-tauri/resources/legal/t3code/ADAPTATIONS.md) · [Privacy](docs/legal/privacy.it.md)
