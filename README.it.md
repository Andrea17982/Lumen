<div align="center">
  <img src="src/brand/app-icon.svg" width="76" height="76" alt="Lumen">
  <h1>Lumen</h1>
  <p><strong>L'ennesimo aggregatore di AI Subscriptions. Stavolta con stile e un'auto mode.</strong></p>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/releases/latest">Download</a> ·
    <a href="docs/README.md">Documentazione (EN)</a> ·
    <a href="README.md">English</a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/conversation-dark.png">
  <img src="docs/images/conversation.png" alt="Lumen con un task concluso: la richiesta, i passaggi raccolti in una riga e la risposta con cosa è cambiato e cosa è stato verificato">
</picture>

Vi spiego subito perché mai è nato Lumen. Pago Claude, ChatGPT e un paio di altre cose, e mi ero stancato di decidere quale applicazione aprire, quale configurare e come gestire lo stesso progetto su due app con sessioni diverse quando puntualmente finivo i Token. Lumen è quello che volevo al posto di tutto questo e che purtroppo non ho avuto da altre app concorrenti.

Non voglio stare a cambiare settaggi su settaggi, e non voglio andare a dover scegliere per ogni singola task quale modello usare, quale effort, centellinare i miei token e pensare a cosa sia meglio affidare a chi, con la paura costante di usare contesto non in cache e bruciare l'utilizzo in pochi minuti. Provatelo, e se non vi piace disinstallatelo, o magari fatene una vostra fork, modificatelo, mandate Pull Request, aprite Issues, a voi la scelta!

È gratuito, con licenza MIT, ed è ancora in alpha.

## Cosa fa

- **Sceglie l'agente al posto tuo, e impara i tuoi gusti.** Il migliore disponibile in quel momento per la vostra richiesta, con modello e ragionamento: te lo mostra prima di partire, puoi tenerlo o sceglierne un altro, e Lumen impara dalle tue scelte per le richieste simili; se una quota finisce, ne continua un altro senza rifare quello che era già finito. Gli agenti comunicano fra loro facilmente evitando di dover creare continui handoff tra le app proprietarie.
- **Si ferma quando deve.** Proprio come le CLI native, ha un sistema di permessi che ti consente di gestire gli agenti in sola lettura, in edits con approvazioni, o col pilota automatico.
- **Divide da solo i task grandi con Orchestra.** Con Auto in Massima qualità, un lavoro grande con più parti viene pianificato da un modello e diviso tra i tuoi agenti, anche da abbonamenti diversi, dopo che approvi il piano.
- **Si ricorda del progetto.** Le decisioni finiscono in `LUMEN.md`, che ogni agente legge. Questo file punta a fare da memoria condivisa rimpiazzando le molteplici cartelle per Claude, Codex ecc... creando un'unica fonte di verità.
- **Continua a lavorare.** Chiudi la finestra e il lavoro va avanti in background. O magari preferite che l'applicazione venga chiusa e non finisca nella Notification Tray, a voi la scelta.
- **Mantiene leggibile l'output dei tool.** I log lunghi di build e test vengono compattati mantenendo il segnale; i fallimenti, i formati macchina e il log completo in `.lumen/spill/` restano intatti.

**Integrato, e misurato prima di entrare** ([numeri](docs/validation.md#measured-changes)):

- **Code Mode** (Automatico di default) raggruppa molte chiamate ai tool in uno script, sulla scia dell'approccio sperimentale di Anthropic.
- Le **risposte essenziali**, attive di default per ogni agente tranne Codex, danno le stesse regole per risposte brevi e modifiche minime, condensate da [Chisle](https://github.com/JayPokale/Chisle).
- L'**output compatto dei comandi**, attivo di default per Claude Code in Autopilota, fa passare i suoi comandi shell da [RTK](https://github.com/rtk-ai/rtk), incluso: circa il 15% di chiamate ai tool in meno, con tutte le risposte ancora corrette.
- **Il browser [Moli](https://github.com/lexmount/moli)** restituisce il contenuto principale della pagina (dialoghi e avvisi compresi) e, dopo un clic, solo ciò che è cambiato.
- **I risultati JSON grandi** dei tool MCP arrivano al modello come una proiezione breve, con il risultato completo a una lettura di distanza.

Tutto insieme, su sei attività contro Lumen con ogni risparmio spento: dal 18% al 35% di token in meno su ciascuno dei quattro agenti, circa il 30% di chiamate ai tool in meno su Codex e OpenCode, e Claude Code ha risposto bene a 12 su 12 invece di 10 su 12.

Provati e lasciati fuori, con i numeri nella stessa pagina: Code Mode per Codex, un pacchetto di review, la memoria ordinata per pertinenza, un diario delle riparazioni, [context-mode](https://github.com/mksglu/context-mode) e [Graphiti](https://github.com/getzep/graphiti).

<img src="docs/images/settings.png" alt="Impostazioni di Lumen con risposte essenziali e Code Mode">

<img src="docs/images/accounts.png" alt="Configurazione degli account dei provider in Lumen">

## Download

Consulta la [release 0.25.0](https://github.com/Andrea17982/Lumen/releases/tag/v0.25.0) per i pacchetti disponibili e i checksum SHA-256. La distribuzione prevede Windows x64 (setup e portable), macOS universale e Linux x64 (Debian e Ubuntu). Windows può mostrare un avviso perché i pacchetti non sono firmati.

Per compilare Lumen dai sorgenti, segui la [guida di sviluppo](docs/development.md).

## Da sapere

Autopilota dà agli agenti un accesso ampio al computer e non è una sandbox. Lumen non tocca le credenziali dei provider: ogni CLI fa il login da sé, e le chiavi API finiscono nel portachiavi di sistema. [Validazione](docs/validation.md) · [Sicurezza](SECURITY.md)

## Come è fatto

Codice, test e documentazione li scrive Claude Code sotto la mia direzione; le decisioni di prodotto sono mie. È una dichiarazione, non un audit di sicurezza.

Grazie a **Theo / pingdotgg, T3 Tools Inc. e ai contributor di T3 Code**: Lumen adatta parti del design di T3 Code ([fonti e modifiche](src-tauri/resources/legal/t3code/ADAPTATIONS.md)). Grazie anche a **Jay Pokale** per [Chisle](https://github.com/JayPokale/Chisle), di cui le risposte essenziali condensano le regole, agli **autori di [RTK](https://github.com/rtk-ai/rtk)**, la cui edizione Apache-2.0 è inclusa per l'output compatto dei comandi, e a **[Moli](https://github.com/lexmount/moli)**, il browser incluso. [Licenze](THIRD_PARTY_NOTICES.md). Ciò non implica alcun endorsement.

Bug e idee nelle [Issues](https://github.com/Andrea17982/Lumen/issues). Se vuoi sostenerlo c'è [PayPal](https://www.paypal.com/cgi-bin/webscr?cmd=_donations&business=andreanastrobusiness1999%40gmail.com&currency_code=EUR&item_name=Support%20Lumen); non sblocca nulla. — Andrea

MIT © 2026 Andrea17982. Non affiliato con Anthropic, OpenAI, Google o con gli altri provider citati.
