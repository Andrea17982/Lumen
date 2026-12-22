# Lumen — Informativa privacy

Ultimo aggiornamento: 22 dicembre 2026 · [English](privacy.md)

Lumen è un'applicazione desktop locale. Non esiste un cloud Lumen, non c'è telemetria né tracciamento. Questa informativa spiega cosa resta sul tuo dispositivo e le poche richieste di rete che Lumen stesso effettua.

## 1. Titolare e contatti

Titolare: Andrea17982, sviluppatore indipendente di Lumen. Contatto: andreanastrobusiness1999@gmail.com o le [issue pubbliche](https://github.com/Andrea17982/Lumen/issues) (non pubblicare segreti). Per gli acquisti, Polar è il Merchant of Record e tratta i dati di pagamento e fatturazione secondo la propria informativa.

## 2. Cosa conserva Lumen sul tuo computer

Lumen conserva i dati solo nella propria cartella dati (e nelle cartelle che aggiungi come progetti): progetti, conversazioni, messaggi, output dei tool, esiti dei check, metadati dei worktree e backup (`lumen.db`, journal, `backups/`, `audit/`, `worktrees/`, `workstate/`); metadati di account e impostazioni, istantanee di quota e storico d'uso; credenziali gestite dalle CLI ufficiali nei loro profili (Lumen non le copia), chiavi API e login annuale di Claude Code nel portachiavi del sistema operativo; per Pro il record `license.json` (senza chiave) e la chiave nel portachiavi; profili/screenshot Moli sotto `.lumen/`; file diagnostici (`service.log`, `logins.log`, marcatori di aggiornamento).

Questi dati restano sul dispositivo e non vengono inviati da Lumen. Possono contenere dati personali inseriti in richieste, file, screenshot o output delle CLI. Proteggi account del sistema e disco, oscura prima di condividere e cancella conversazioni/account o la cartella dati quando non servono più. Rimuovere un account elimina anche le voci corrispondenti nel portachiavi gestite da Lumen, dove supportato.

Lumen Intelligence conserva in locale gli identificativi dei modelli, le categorie delle richieste, la difficoltà, il livello di ragionamento, la durata, gli indicatori di esito, i costi stimati quando disponibili, i punteggi dei test sintetici e le decisioni di Auto. Questi dati escludono il testo delle richieste, le risposte e i file del progetto. Il ripristino di Intelligence cancella il suo registro. La cache dei metadati e i contatori giornalieri dei test restano nella cartella dati.

## 3. Richieste di rete effettuate da Lumen

Lumen non fa da proxy di inferenza e non ha server propri. L'applicazione contatta solo:

1. **Verifica licenza (Pro).** All'attivazione e nei controlli giornalieri (o ogni ora senza risposta), Lumen chiama gli endpoint pubblici del portale clienti di Polar su `api.polar.sh` con chiave di licenza, identificativi di organizzazione e beneficio, identificativo di attivazione e una etichetta con sistema operativo e istanza casuale. La risposta registra stato e date della licenza. Serve per erogare Pro (base giuridica: contratto). La mancata connessione non revoca subito Pro (tolleranza offline di 14 giorni). I dati di carta/conto si inseriscono nel checkout di Polar e non sono visti né conservati da Lumen.
2. **Controllo aggiornamenti.** Le build release controllano le Release GitHub del progetto (`github.com/Andrea17982/Lumen`) all'avvio e ogni sei ore per una versione firmata più recente. GitHub riceve i normali dati di connessione (IP, user agent, orario). Nulla viene scaricato fino a tua richiesta; manifest e pacchetti arrivano da GitHub Releases. Base giuridica: legittimo interesse a fornire aggiornamenti sicuri (o consenso dove richiesto).
3. **Navigazione con Moli.** Se un agente usa browser/ricerca Moli (DuckDuckGo, poi Brave) o apre un URL, Moli scarica direttamente dal tuo dispositivo; quei siti ricevono richieste e cookie/profili nel profilo Moli isolato dell'app. L'azione nasce dal tuo task: non navigare pagine di cui non ti fidi.
4. **Agenti e provider API configurati.** Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid, Ollama e gli account API si collegano ai rispettivi provider con i propri account, termini e informative, direttamente dal tuo dispositivo. Lumen non riceve quelle richieste. Le richieste API vanno a endpoint HTTPS fissi, senza proxy né redirect.

5. **Aggiornamenti facoltativi di Intelligence.** Se attivi gli aggiornamenti online, Lumen scarica specifiche e prezzi dei modelli da `models.dev`. Se imposti anche `ARTIFICIAL_ANALYSIS_API_KEY` nell'ambiente del servizio, Lumen invia tale chiave ad `artificialanalysis.ai` per ottenere i punteggi dei benchmark. Entrambi i servizi ricevono i normali dati di connessione come indirizzo IP e orario. Lumen richiede cataloghi completi senza inviare elenchi di account, modelli selezionati in locale, dati di progetto, richieste o storico d'uso.
6. **Test sintetici facoltativi.** Un limite giornaliero superiore a zero autorizza richieste in background con un esercizio fisso tramite Claude Code, Codex o Ollama locale. I test possono consumare quota degli abbonamenti anche se gli aggiornamenti online sono disattivati. Lumen esclude dall'esercizio i contenuti di conversazioni e progetti. Per interrompere la pianificazione dei test imposta il limite a zero.
7. **Importazione di issue, su richiesta.** Quando apri l'anteprima di una issue, Lumen la chiede ad `api.github.com` tramite la CLI GitHub con cui hai effettuato l'accesso, oppure ad `api.linear.app` con la chiave API personale che inserisci. La richiesta contiene il riferimento della issue e le tue credenziali per quel servizio. Lumen usa la chiave Linear solo per quella richiesta e non la conserva. L'anteprima aggiunta alla bozza resta nella cartella dati e arriva all'agente scelto quando invii il messaggio.

Il broker MCP/browser usa loopback locale (capacità casuale in memoria, non esposta in rete). Controllo remoto, quando attivato, apre un listener TLS solo per un progetto scelto su LAN/VPN privata; il telefono parla solo con quel daemon, con abbinamento e chiavi di sessione; il registro audit conserva azioni senza testo dei prompt né chiavi.

## 4. Finalità, basi giuridiche e conservazione

Trattiamo i dati limitati sopra per fornire e proteggere l'app, onorare gli acquisti di licenza, rispettare la legge e rispondere all'assistenza. Basi: contratto (licenza e Pro), legittimo interesse (sicurezza, aggiornamenti, prevenzione abusi) e consenso dove richiesto. I dati locali restano finché non li cancelli; l'app offre controlli di cancellazione e gestione backup/riparazione. Fatture e documenti d'acquisto sono conservati da Polar come Merchant of Record per i termini fiscali e contabili. La corrispondenza di assistenza è conservata solo quanto necessario. Non vendiamo dati personali né li usiamo per pubblicità o profilazione comportamentale.

## 5. Destinatari e trasferimenti internazionali

Destinatari: Polar (Merchant of Record e verifica licenza), GitHub (hosting release e controllo aggiornamenti) e i provider/siti che scegli di usare. Possono trattare dati fuori dallo SEE con le proprie garanzie (per esempio clausole contrattuali standard). Lumen non gestisce server né trasferisce a noi i tuoi dati di progetto locali.

## 6. I tuoi diritti

Ai sensi del GDPR e della legge applicabile puoi chiedere accesso, rettifica, cancellazione, limitazione, portabilità, opposizione al legittimo interesse e revoca del consenso. Quasi tutti i dati sono sul tuo dispositivo, quindi puoi esercitare i diritti cancellandoli direttamente; per i record di licenza usa il portale clienti Polar, per il resto scrivici all'indirizzo sopra. Puoi reclamo al Garante per la protezione dei dati personali o all'autorità di controllo locale. Rispondiamo nei termini di legge.

## 7. Minori e modifiche

Lumen è uno strumento per sviluppatori non rivolto a minori di 16 anni. Possiamo aggiornare l'informativa se cambiano prodotto o legge; valgono data e pagina aggiornate, e le modifiche rilevanti saranno indicate nelle note di rilascio o nell'app. Se una funzione futura aggiungerà un nuovo destinatario di rete, aggiorneremo l'informativa prima o insieme alla funzione; oggi l'elenco della sezione 3 è completo.
