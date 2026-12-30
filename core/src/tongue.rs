//! The same words in other languages. The English line is the key, so the
//! screens stay readable, and a line without a translation is shown in English.
use alloc::string::String;

/// What each language calls itself.
pub const NAMES: [&str; 6] = ["English", "Español", "Português", "Français", "Deutsch", "Italiano"];
const CODES: [&str; 6] = ["en", "es", "pt", "fr", "de", "it"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tongue(pub u8);

impl Tongue {
    /// The language for a system code such as `pt-BR` or `de_DE.UTF-8`.
    pub fn from_code(code: &str) -> Tongue {
        let two = code.get(..2).unwrap_or("");
        Tongue(CODES.iter().position(|c| two.eq_ignore_ascii_case(c)).unwrap_or(0) as u8)
    }
    pub fn code(self) -> &'static str {
        CODES[self.0 as usize % CODES.len()]
    }
    /// The line in this language, or as it is if it isn't one of ours.
    pub fn say<'a>(self, line: &'a str) -> &'a str {
        let Some(i) = (self.0 as usize).checked_sub(1) else { return line };
        LINES.iter().find(|l| l.0 == line).and_then(|l| l.1.get(i)).copied().unwrap_or(line)
    }
    /// The same, with `{0}`, `{1}` and so on filled in.
    pub fn fill(self, line: &str, with: &[&str]) -> String {
        let mut out = String::new();
        let mut rest = self.say(line);
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            let n = rest.as_bytes().get(i + 1).map_or(usize::MAX, |b| b.wrapping_sub(b'0') as usize);
            out.push_str(with.get(n).copied().unwrap_or(""));
            rest = rest.get(i + 3..).unwrap_or("");
        }
        out.push_str(rest);
        out
    }
    /// Why a page didn't come. "date" and the Switch's date means the secure
    /// connection was refused.
    pub fn why(self, why: &str) -> String {
        match why.strip_prefix("date ") {
            Some(day) => self.fill(REFUSED, &[day]),
            None => self.say(why).into(),
        }
    }
    /// "1.5" as it is written in this language.
    pub fn number(self, n: String) -> String {
        if self.0 == 0 { n } else { n.replace('.', ",") }
    }
    /// "Bobiverse, Book 5", as the catalog and our own cards have it.
    pub fn series(self, s: &str) -> String {
        match s.rsplit_once(", Book ") {
            Some((name, n)) => self.fill("{0}, Book {1}", &[name, n]),
            None => s.into(),
        }
    }
    /// A page with its lines in [[brackets]].
    pub fn page(self, page: &str) -> String {
        let mut out = String::with_capacity(page.len());
        let mut rest = page;
        while let Some((before, (line, after))) = rest.split_once("[[").and_then(|(b, r)| Some((b, r.split_once("]]")?))) {
            out.push_str(before);
            out.push_str(if line == "en" { self.code() } else { self.say(line) });
            rest = after;
        }
        out.push_str(rest);
        out
    }
}

const REFUSED: &str = "the secure connection was refused. The Switch's date is {0}; if that's wrong, set it in System Settings";

/// Spanish, Brazilian Portuguese, French, German, Italian.
pub static LINES: &[(&str, [&str; 5])] = &[
    // The library.
    ("Audiobooks for the long way home.", ["Audiolibros para el largo camino a casa.", "Audiolivros para o longo caminho de casa.", "Des livres audio pour le long chemin du retour.", "Hörbücher für den langen Heimweg.", "Audiolibri per la lunga strada verso casa."]),
    ("Nothing to listen to yet. Press Y to add a book from your phone or computer.", ["Aún no hay nada que escuchar. Pulsa Y para añadir un libro desde el móvil o el ordenador.", "Ainda não há nada para ouvir. Aperte Y para adicionar um livro pelo celular ou computador.", "Rien à écouter pour l’instant. Appuyez sur Y pour ajouter un livre depuis un téléphone ou un ordinateur.", "Noch nichts zu hören. Drücke Y, um ein Buch vom Handy oder Computer hinzuzufügen.", "Ancora niente da ascoltare. Premi Y per aggiungere un libro dal telefono o dal computer."]),
    ("Looking for your books…", ["Buscando tus libros…", "Procurando seus livros…", "Recherche de vos livres…", "Deine Bücher werden gesucht…", "Cerco i tuoi libri…"]),
    ("Recent", ["Recientes", "Recentes", "Récents", "Zuletzt", "Recenti"]),
    ("Title", ["Título", "Título", "Titre", "Titel", "Titolo"]),
    ("Author", ["Autor", "Autor", "Auteur", "Autor", "Autore"]),
    ("Series", ["Serie", "Série", "Série", "Reihe", "Serie"]),
    ("No author", ["Sin autor", "Sem autor", "Sans auteur", "Ohne Autor", "Senza autore"]),
    ("Not in a series", ["Sin serie", "Fora de série", "Hors série", "Ohne Reihe", "Senza serie"]),
    ("{0}, Book {1}", ["{0}, libro {1}", "{0}, livro {1}", "{0}, tome {1}", "{0}, Band {1}", "{0}, libro {1}"]),
    ("{0} left", ["quedan {0}", "faltam {0}", "reste {0}", "noch {0}", "mancano {0}"]),
    ("Finished", ["Terminado", "Terminado", "Terminé", "Beendet", "Finito"]),
    ("GB", ["GB", "GB", "Go", "GB", "GB"]),
    ("MB", ["MB", "MB", "Mo", "MB", "MB"]),
    ("MP3 folder", ["Carpeta MP3", "Pasta MP3", "Dossier MP3", "MP3-Ordner", "Cartella MP3"]),
    ("Nothing here matches “{0}”.", ["Nada coincide con «{0}».", "Nada corresponde a “{0}”.", "Rien ne correspond à « {0} ».", "Nichts passt zu „{0}“.", "Niente corrisponde a “{0}”."]),
    ("It looks in titles, authors, narrators and series.", ["Busca en títulos, autores, narradores y series.", "A busca olha títulos, autores, narradores e séries.", "La recherche porte sur les titres, auteurs, narrateurs et séries.", "Gesucht wird in Titeln, Autoren, Sprechern und Reihen.", "Cerca tra titoli, autori, narratori e serie."]),
    ("Title, author, narrator or series", ["Título, autor, narrador o serie", "Título, autor, narrador ou série", "Titre, auteur, narrateur ou série", "Titel, Autor, Sprecher oder Reihe", "Titolo, autore, narratore o serie"]),
    ("Copy-protected", ["Protegido", "Protegido", "Protégé", "Kopiergeschützt", "Protetto"]),
    ("Can't be played", ["No se puede leer", "Não dá para tocar", "Illisible", "Nicht abspielbar", "Non riproducibile"]),
    ("Its MP3s don't match", ["MP3 incompatibles", "MP3s incompatíveis", "MP3 incompatibles", "MP3s passen nicht", "MP3 incompatibili"]),
    ("Several books in one zip", ["Varios libros en un zip", "Vários livros em um zip", "Plusieurs livres en un zip", "Mehrere Bücher im Zip", "Più libri in uno zip"]),
    ("No room to unpack it", ["Sin espacio para extraer", "Sem espaço para extrair", "Pas assez de place", "Kein Platz zum Entpacken", "Spazio insufficiente"]),
    // What the buttons do.
    ("Add books", ["Añadir libros", "Adicionar livros", "Ajouter des livres", "Bücher hinzufügen", "Aggiungi libri"]),
    ("Quit", ["Salir", "Sair", "Quitter", "Beenden", "Esci"]),
    ("Search again", ["Buscar de nuevo", "Buscar de novo", "Nouvelle recherche", "Neu suchen", "Cerca ancora"]),
    ("Show all", ["Ver todo", "Ver tudo", "Tout voir", "Alle zeigen", "Mostra tutti"]),
    ("Carry on", ["Seguir", "Continuar", "Reprendre", "Weiterhören", "Riprendi"]),
    ("Listen", ["Escuchar", "Ouvir", "Écouter", "Anhören", "Ascolta"]),
    ("Details", ["Detalles", "Detalhes", "Détails", "Details", "Dettagli"]),
    ("Search", ["Buscar", "Buscar", "Chercher", "Suchen", "Cerca"]),
    ("Letter", ["Letra", "Letra", "Lettre", "Buchstabe", "Lettera"]),
    ("Now playing", ["En curso", "Tocando", "En cours", "Läuft gerade", "In ascolto"]),
    ("Back to the book", ["Volver al libro", "Voltar ao livro", "Retour au livre", "Zum Buch", "Torna al libro"]),
    ("Pause", ["Pausa", "Pausar", "Pause", "Pause", "Pausa"]),
    ("Play", ["Reproducir", "Tocar", "Lire", "Abspielen", "Riproduci"]),
    ("Chapter", ["Capítulo", "Capítulo", "Chapitre", "Kapitel", "Capitolo"]),
    ("Speed", ["Velocidad", "Velocidade", "Vitesse", "Tempo", "Velocità"]),
    ("Sleep", ["Dormir", "Dormir", "Minuterie", "Schlafen", "Timer"]),
    ("Screen off", ["Apagar pantalla", "Apagar tela", "Éteindre l’écran", "Bildschirm aus", "Spegni schermo"]),
    ("Chapters", ["Capítulos", "Capítulos", "Chapitres", "Kapitel", "Capitoli"]),
    ("Bookmarks", ["Marcadores", "Marcadores", "Signets", "Lesezeichen", "Segnalibri"]),
    ("Library", ["Biblioteca", "Biblioteca", "Bibliothèque", "Bibliothek", "Libreria"]),
    ("Go there", ["Ir ahí", "Ir para lá", "Y aller", "Dorthin", "Vai lì"]),
    ("Page", ["Página", "Página", "Page", "Seite", "Pagina"]),
    ("Back", ["Atrás", "Voltar", "Retour", "Zurück", "Indietro"]),
    ("Remove", ["Quitar", "Remover", "Retirer", "Entfernen", "Rimuovi"]),
    ("Add one here", ["Añadir uno aquí", "Adicionar um aqui", "En ajouter un ici", "Hier eins setzen", "Aggiungine uno qui"]),
    ("Change", ["Cambiar", "Mudar", "Modifier", "Ändern", "Cambia"]),
    ("Choose", ["Elegir", "Escolher", "Choisir", "Wählen", "Scegli"]),
    ("Find details", ["Buscar detalles", "Buscar detalhes", "Chercher les détails", "Details suchen", "Cerca dettagli"]),
    ("Delete", ["Borrar", "Apagar", "Supprimer", "Löschen", "Elimina"]),
    ("Keep it", ["Conservarlo", "Manter", "Le garder", "Behalten", "Tienilo"]),
    ("Use this one", ["Usar este", "Usar este", "Choisir celui-ci", "Dieses nehmen", "Usa questo"]),
    ("Search for something else", ["Buscar otra cosa", "Buscar outra coisa", "Chercher autre chose", "Etwas anderes suchen", "Cerca altro"]),
    ("Done", ["Listo", "Pronto", "Terminé", "Fertig", "Fatto"]),
    // Listening.
    ("{0}, read by {1}", ["{0}, leído por {1}", "{0}, narrado por {1}", "{0}, lu par {1}", "{0}, gelesen von {1}", "{0}, letto da {1}"]),
    ("Read by {0}", ["Leído por {0}", "Narrado por {0}", "Lu par {0}", "Gelesen von {0}", "Letto da {0}"]),
    ("Part {0}", ["Parte {0}", "Parte {0}", "Partie {0}", "Teil {0}", "Parte {0}"]),
    ("Chapter {0} of {1}, {2} left in it", ["Capítulo {0} de {1}, le quedan {2}", "Capítulo {0} de {1}, faltam {2}", "Chapitre {0} sur {1}, reste {2}", "Kapitel {0} von {1}, noch {2}", "Capitolo {0} di {1}, mancano {2}"]),
    ("Opening…", ["Abriendo…", "Abrindo…", "Ouverture…", "Wird geöffnet…", "Apertura…"]),
    ("Sleep at chapter end", ["Hasta fin de capítulo", "Até o fim do capítulo", "Arrêt en fin de chapitre", "Bis Kapitelende", "Stop a fine capitolo"]),
    ("Sleep in {0}", ["Se apaga en {0}", "Desliga em {0}", "Arrêt dans {0}", "Stopp in {0}", "Stop tra {0}"]),
    ("No sleep timer", ["Sin temporizador", "Sem timer", "Sans minuterie", "Kein Schlaftimer", "Nessun timer"]),
    ("Playing", ["Sonando", "Tocando", "Lecture", "Läuft", "In ascolto"]),
    ("Paused", ["En pausa", "Pausado", "En pause", "Pausiert", "In pausa"]),
    ("Options", ["Opciones", "Opções", "Options", "Optionen", "Opzioni"]),
    ("  slow", ["  lento", "  lento", "  lent", "  langsam", "  lento"]),
    ("  very slow", ["  muy lento", "  muito lento", "  très lent", "  sehr langsam", "  lentissimo"]),
    ("Back to {0}", ["Volver a {0}", "Voltar a {0}", "Retour à {0}", "Zurück zu {0}", "Torna a {0}"]),
    ("Bookmark", ["Marcador", "Marcador", "Signet", "Lesezeichen", "Segnalibro"]),
    ("{0} to go", ["faltan {0}", "faltam {0}", "encore {0}", "noch {0}", "mancano {0}"]),
    ("Home.", ["En casa.", "Em casa.", "Arrivé.", "Zu Hause.", "A casa."]),
    ("{0}, {1} in", ["{0}, a los {1}", "{0}, aos {1}", "{0}, à {1}", "{0}, bei {1}", "{0}, a {1}"]),
    ("None in this book yet. Press Y here, or Down while listening.", ["Aún no hay ninguno en este libro. Pulsa Y aquí, o Abajo mientras escuchas.", "Ainda não há nenhum neste livro. Aperte Y aqui, ou Baixo enquanto ouve.", "Aucun dans ce livre pour l’instant. Appuyez sur Y ici, ou sur Bas pendant l’écoute.", "In diesem Buch noch keine. Drücke hier Y oder beim Hören Unten.", "Ancora nessuno in questo libro. Premi Y qui, o Giù mentre ascolti."]),
    // Short messages.
    ("Finished: {0}", ["Terminado: {0}", "Terminado: {0}", "Terminé : {0}", "Beendet: {0}", "Finito: {0}"]),
    ("Good night. Sleep timer: {0}.", ["Buenas noches. Temporizador: {0}.", "Boa noite. Timer: {0}.", "Bonne nuit. Minuterie : {0}.", "Gute Nacht. Schlaftimer: {0}.", "Buonanotte. Timer: {0}."]),
    ("end of chapter", ["fin de capítulo", "fim do capítulo", "fin du chapitre", "Kapitelende", "fine capitolo"]),
    ("Bookmark at {0}", ["Marcador en {0}", "Marcador em {0}", "Signet à {0}", "Lesezeichen bei {0}", "Segnalibro a {0}"]),
    ("Done. Restart the Switch to finish.", ["Listo. Reinicia la Switch para terminar.", "Pronto. Reinicie o Switch para concluir.", "C’est fait. Redémarrez la Switch pour terminer.", "Fertig. Starte die Switch neu, damit es wirkt.", "Fatto. Riavvia la Switch per completare."]),
    ("Couldn't change Atmosphère's settings file.", ["No se pudo cambiar el archivo de ajustes de Atmosphère.", "Não foi possível alterar o arquivo de configurações do Atmosphère.", "Impossible de modifier le fichier de réglages d’Atmosphère.", "Atmosphères Einstellungsdatei ließ sich nicht ändern.", "Impossibile modificare il file di impostazioni di Atmosphère."]),
    ("Details updated.", ["Detalles actualizados.", "Detalhes atualizados.", "Détails mis à jour.", "Details aktualisiert.", "Dettagli aggiornati."]),
    ("Deleted.", ["Borrado.", "Apagado.", "Supprimé.", "Gelöscht.", "Eliminato."]),
    ("Couldn't delete it.", ["No se pudo borrar.", "Não foi possível apagar.", "Impossible de le supprimer.", "Löschen nicht möglich.", "Impossibile eliminarlo."]),
    ("Sleep timer: stopped here.", ["Temporizador: parado aquí.", "Timer: parou aqui.", "Minuterie : arrêt ici.", "Schlaftimer: hier angehalten.", "Timer: fermato qui."]),
    // Options.
    ("Volume boost, for this book", ["Más volumen, para este libro", "Mais volume, para este livro", "Volume renforcé, pour ce livre", "Lauter, nur dieses Buch", "Volume extra, per questo libro"]),
    ("Sleep timer that starts itself at night", ["Temporizador automático de noche", "Timer automático à noite", "Minuterie automatique la nuit", "Schlaftimer nachts von selbst", "Timer automatico di notte"]),
    ("Night begins", ["Empieza la noche", "Início da noite", "Début de la nuit", "Nacht beginnt", "Inizio della notte"]),
    ("Night ends", ["Termina la noche", "Fim da noite", "Fin de la nuit", "Nacht endet", "Fine della notte"]),
    ("Next book in the series", ["Siguiente libro de la serie", "Próximo livro da série", "Livre suivant de la série", "Nächstes Buch der Reihe", "Libro successivo della serie"]),
    ("Buttons on Bluetooth headphones", ["Botones de auriculares Bluetooth", "Botões de fones Bluetooth", "Boutons du casque Bluetooth", "Tasten am Bluetooth-Kopfhörer", "Pulsanti delle cuffie Bluetooth"]),
    ("Language", ["Idioma", "Idioma", "Langue", "Sprache", "Lingua"]),
    ("About this book", ["Sobre este libro", "Sobre este livro", "À propos de ce livre", "Über dieses Buch", "Informazioni sul libro"]),
    ("Off", ["No", "Não", "Non", "Aus", "No"]),
    ("On", ["Sí", "Sim", "Oui", "An", "Sì"]),
    ("On after a restart", ["Sí, tras reiniciar", "Sim, após reiniciar", "Oui, après redémarrage", "An nach Neustart", "Sì, dopo il riavvio"]),
    ("Starts by itself", ["Empieza solo", "Começa sozinho", "Démarre tout seul", "Startet von selbst", "Parte da solo"]),
    ("Asks first", ["Pregunta antes", "Pergunta antes", "Demande d’abord", "Fragt vorher", "Prima chiede"]),
    ("{0} (the Switch's)", ["{0} (el de la Switch)", "{0} (o do Switch)", "{0} (celle de la Switch)", "{0} (wie die Switch)", "{0} (quella della Switch)"]),
    ("Makes a quiet recording louder. Loud parts are held back, so nothing crackles.", ["Sube una grabación baja. Las partes fuertes se contienen para que nada crepite.", "Aumenta uma gravação baixa. As partes altas são contidas para nada estourar.", "Rend plus fort un enregistrement faible. Les passages forts sont retenus, sans grésillement.", "Macht leise Aufnahmen lauter. Laute Stellen werden gebremst, damit nichts knackt.", "Alza una registrazione bassa. Le parti forti sono contenute, così nulla gracchia."]),
    ("Starts when you listen at night, unless a timer is already on. The Switch's clock says {0}.", ["Se activa si escuchas de noche y no hay otro temporizador. El reloj de la Switch marca las {0}.", "Liga quando você ouve à noite, se não houver outro timer. O relógio do Switch marca {0}.", "Démarre quand vous écoutez la nuit, sauf si une minuterie tourne déjà. Heure de la Switch : {0}.", "Startet, wenn du nachts hörst und noch kein Timer läuft. Die Uhr der Switch zeigt {0}.", "Parte quando ascolti di notte, se non c’è già un timer. L’orologio della Switch segna {0}."]),
    ("The Switch doesn't know what time it is, so this can't work now.", ["La Switch no sabe qué hora es, así que ahora no puede funcionar.", "O Switch não sabe que horas são, então isso não funciona agora.", "La Switch ne connaît pas l’heure, cela ne peut donc pas marcher pour l’instant.", "Die Switch kennt die Uhrzeit nicht, darum geht das gerade nicht.", "La Switch non sa che ore sono, quindi ora non può funzionare."]),
    ("When a book ends. It never does so if nothing was pressed for three hours.", ["Cuando termina un libro. No lo hace si no se ha pulsado nada en tres horas.", "Quando um livro termina. Não acontece se nada foi apertado por três horas.", "À la fin d’un livre. Jamais si aucun bouton n’a été pressé depuis trois heures.", "Wenn ein Buch endet. Nicht, wenn drei Stunden lang nichts gedrückt wurde.", "Quando finisce un libro. Mai se non si preme nulla da tre ore."]),
    ("Play and pause, and 30 seconds back or on.", ["Reproducir y pausar, y 30 segundos atrás o adelante.", "Tocar e pausar, e 30 segundos para trás ou para frente.", "Lecture et pause, et 30 secondes en arrière ou en avant.", "Wiedergabe und Pause, und 30 Sekunden zurück oder vor.", "Riproduci e pausa, e 30 secondi indietro o avanti."]),
    ("Press A to turn them on.", ["Pulsa A para activarlos.", "Aperte A para ativá-los.", "Appuyez sur A pour les activer.", "Drücke A, um sie einzuschalten.", "Premi A per attivarli."]),
    // The end of a book.
    ("Home. You finished this one.", ["En casa. Has terminado este libro.", "Em casa. Você terminou este livro.", "Arrivé. Vous avez fini ce livre.", "Zu Hause. Dieses Buch ist zu Ende.", "A casa. Hai finito questo libro."]),
    ("Next: {0}", ["Siguiente: {0}", "Próximo: {0}", "Suivant : {0}", "Als Nächstes: {0}", "Prossimo: {0}"]),
    ("It starts by itself. Press any button to stop that.", ["Empieza solo. Pulsa cualquier botón para evitarlo.", "Começa sozinho. Aperte qualquer botão para impedir.", "Il démarre tout seul. Appuyez sur un bouton pour l’empêcher.", "Es startet von selbst. Zum Anhalten eine beliebige Taste drücken.", "Parte da solo. Premi un pulsante qualsiasi per fermarlo."]),
    ("It waits for you.", ["Te espera.", "Ele espera por você.", "Il vous attend.", "Es wartet auf dich.", "Ti aspetta."]),
    ("There is no later book of this series here to go on with.", ["Aquí no hay ningún libro posterior de esta serie.", "Não há um livro seguinte desta série aqui.", "Il n’y a pas de tome suivant de cette série ici.", "Hier gibt es keinen späteren Band dieser Reihe.", "Qui non c’è un libro successivo di questa serie."]),
    ("Play {0}", ["Escuchar {0}", "Ouvir {0}", "Écouter {0}", "{0} anhören", "Ascolta {0}"]),
    ("Keep it, and go to the library", ["Conservarlo e ir a la biblioteca", "Manter e ir para a biblioteca", "Le garder et aller à la bibliothèque", "Behalten und zur Bibliothek", "Tienilo e vai alla libreria"]),
    ("Delete it and free {0}", ["Borrarlo y liberar {0}", "Apagar e liberar {0}", "Le supprimer et libérer {0}", "Löschen und {0} freigeben", "Eliminalo e libera {0}"]),
    // The question about headphones.
    ("Use the buttons on your headphones?", ["¿Usar los botones de tus auriculares?", "Usar os botões dos seus fones?", "Utiliser les boutons de votre casque ?", "Tasten am Kopfhörer benutzen?", "Usare i pulsanti delle cuffie?"]),
    ("The Switch ignores the pause button on Bluetooth headphones unless a system setting is on. Marlow can add that setting to Atmosphère's settings file on the SD card.\n\nIt applies to the whole Switch, from the next restart. This is only asked once; you can change your mind under Options while listening.", [
        "La Switch ignora el botón de pausa de los auriculares Bluetooth si no se activa un ajuste del sistema. Marlow puede añadirlo al archivo de ajustes de Atmosphère en la tarjeta SD.\n\nAfecta a toda la Switch desde el próximo reinicio. Solo se pregunta una vez; puedes cambiar de idea en Opciones mientras escuchas.",
        "O Switch ignora o botão de pausa dos fones Bluetooth se um ajuste do sistema não estiver ativo. O Marlow pode adicioná-lo ao arquivo de configurações do Atmosphère no cartão SD.\n\nVale para todo o Switch, a partir do próximo reinício. Só perguntamos uma vez; você pode mudar de ideia em Opções enquanto ouve.",
        "La Switch ignore le bouton pause des casques Bluetooth sauf si un réglage système est activé. Marlow peut l’ajouter au fichier de réglages d’Atmosphère sur la carte SD.\n\nIl vaut pour toute la Switch, dès le prochain redémarrage. La question n’est posée qu’une fois ; vous pouvez changer d’avis dans Options pendant l’écoute.",
        "Die Switch ignoriert die Pausetaste von Bluetooth-Kopfhörern, solange eine Systemeinstellung aus ist. Marlow kann sie in Atmosphères Einstellungsdatei auf der SD-Karte eintragen.\n\nSie gilt für die ganze Switch, ab dem nächsten Neustart. Diese Frage kommt nur einmal; beim Hören kannst du es unter Optionen noch ändern.",
        "La Switch ignora il tasto pausa delle cuffie Bluetooth se un’impostazione di sistema non è attiva. Marlow può aggiungerla al file di impostazioni di Atmosphère sulla scheda SD.\n\nVale per tutta la Switch, dal prossimo riavvio. Lo chiediamo una volta sola; puoi cambiare idea in Opzioni mentre ascolti.",
    ]),
    ("No thanks", ["No, gracias", "Não, obrigado", "Non merci", "Nein danke", "No, grazie"]),
    ("Turn them on", ["Activarlos", "Ativar", "Les activer", "Einschalten", "Attivali"]),
    // About a book, and deleting it.
    ("No match in Audible's catalog. Press Y to look for it yourself.", ["Sin resultados en el catálogo de Audible. Pulsa Y para buscarlo tú.", "Nada no catálogo da Audible. Aperte Y para buscar você mesmo.", "Aucun résultat dans le catalogue d’Audible. Appuyez sur Y pour chercher vous-même.", "Kein Treffer im Audible-Katalog. Drücke Y, um selbst zu suchen.", "Nessun risultato nel catalogo di Audible. Premi Y per cercarlo tu."]),
    ("Not looked up yet. Marlow keeps trying while there is internet; press Y to search now.", ["Aún sin buscar. Marlow lo intenta mientras haya internet; pulsa Y para buscar ahora.", "Ainda não pesquisado. O Marlow continua tentando enquanto houver internet; aperte Y para buscar agora.", "Pas encore recherché. Marlow réessaie tant qu’il y a internet ; appuyez sur Y pour chercher maintenant.", "Noch nicht nachgeschlagen. Marlow versucht es weiter, solange es Internet gibt; drücke Y, um jetzt zu suchen.", "Non ancora cercato. Marlow continua a provare finché c’è internet; premi Y per cercare ora."]),
    ("No description. Press Y to look for one.", ["Sin descripción. Pulsa Y para buscar una.", "Sem descrição. Aperte Y para buscar uma.", "Pas de description. Appuyez sur Y pour en chercher une.", "Keine Beschreibung. Drücke Y, um eine zu suchen.", "Nessuna descrizione. Premi Y per cercarne una."]),
    ("You finished this one. Delete it?", ["Has terminado este libro. ¿Borrarlo?", "Você terminou este livro. Apagar?", "Vous avez fini ce livre. Le supprimer ?", "Dieses Buch ist zu Ende. Löschen?", "Hai finito questo libro. Eliminarlo?"]),
    ("Delete this book?", ["¿Borrar este libro?", "Apagar este livro?", "Supprimer ce livre ?", "Dieses Buch löschen?", "Eliminare questo libro?"]),
    ("This deletes the file from the SD card. It can't be undone.\nYour place is kept, in case you add the same file again.", ["Se borrará el archivo de la tarjeta SD. No se puede deshacer.\nSe guarda por dónde ibas, por si vuelves a añadir el mismo archivo.", "Isto apaga o arquivo do cartão SD. Não dá para desfazer.\nSua posição fica salva, caso você adicione o mesmo arquivo de novo.", "Le fichier sera supprimé de la carte SD. C’est définitif.\nVotre position est conservée, au cas où vous rajouteriez le même fichier.", "Die Datei wird von der SD-Karte gelöscht. Das geht nicht rückgängig.\nDeine Stelle bleibt gespeichert, falls du dieselbe Datei wieder hinzufügst.", "Il file verrà eliminato dalla scheda SD. Non si può annullare.\nIl punto in cui eri resta salvato, se aggiungi di nuovo lo stesso file."]),
    ("This deletes all its MP3s from the SD card. It can't be undone.\nYour place is kept, in case you add the same folder again.", ["Se borrarán todos sus MP3 de la tarjeta SD. No se puede deshacer.\nSe guarda por dónde ibas, por si vuelves a añadir la misma carpeta.", "Isto apaga todos os MP3s dele do cartão SD. Não dá para desfazer.\nSua posição fica salva, caso você adicione a mesma pasta de novo.", "Tous ses MP3 seront supprimés de la carte SD. C’est définitif.\nVotre position est conservée, au cas où vous rajouteriez le même dossier.", "Alle seine MP3s werden von der SD-Karte gelöscht. Das geht nicht rückgängig.\nDeine Stelle bleibt gespeichert, falls du denselben Ordner wieder hinzufügst.", "Tutti i suoi MP3 verranno eliminati dalla scheda SD. Non si può annullare.\nIl punto in cui eri resta salvato, se aggiungi di nuovo la stessa cartella."]),
    ("Your {0} copy stays.", ["Tu copia en {0} se queda.", "Sua cópia em {0} fica.", "Votre copie {0} reste.", "Deine Kopie ({0}) bleibt.", "La tua copia {0} resta."]),
    // Looking a book up.
    ("Which book is this?", ["¿Qué libro es este?", "Que livro é este?", "Quel est ce livre ?", "Welches Buch ist das?", "Che libro è questo?"]),
    ("Your file runs {0}. The right one should be about as long.", ["Tu archivo dura {0}. El correcto debería durar más o menos lo mismo.", "Seu arquivo dura {0}. O certo deve ter mais ou menos a mesma duração.", "Votre fichier dure {0}. Le bon devrait avoir à peu près la même durée.", "Deine Datei dauert {0}. Das richtige Buch sollte etwa gleich lang sein.", "Il tuo file dura {0}. Quello giusto dovrebbe durare più o meno lo stesso."]),
    ("Title, author or Audible ID", ["Título, autor o ID de Audible", "Título, autor ou ID da Audible", "Titre, auteur ou identifiant Audible", "Titel, Autor oder Audible-ID", "Titolo, autore o ID Audible"]),
    ("Looking in Audible's catalog…", ["Buscando en el catálogo de Audible…", "Procurando no catálogo da Audible…", "Recherche dans le catalogue d’Audible…", "Suche im Audible-Katalog…", "Cerco nel catalogo di Audible…"]),
    ("Couldn't search Audible: {0}.", ["No se pudo buscar en Audible: {0}.", "Não foi possível buscar na Audible: {0}.", "Recherche impossible sur Audible : {0}.", "Suche bei Audible nicht möglich: {0}.", "Impossibile cercare su Audible: {0}."]),
    ("it sent something Marlow can't read", ["envió algo que Marlow no puede leer", "enviou algo que o Marlow não consegue ler", "la réponse est illisible pour Marlow", "die Antwort kann Marlow nicht lesen", "ha inviato qualcosa che Marlow non sa leggere"]),
    (REFUSED, ["la conexión segura fue rechazada. La fecha de la Switch es {0}; si no es correcta, cámbiala en la configuración", "a conexão segura foi recusada. A data do Switch é {0}; se estiver errada, ajuste-a nas configurações", "la connexion sécurisée a été refusée. La Switch est à la date du {0} ; si elle est fausse, corrigez-la dans les paramètres", "die sichere Verbindung wurde abgelehnt. Das Datum der Switch ist {0}; falls es falsch ist, stelle es in den Systemeinstellungen ein", "la connessione sicura è stata rifiutata. La data della Switch è {0}; se è sbagliata, correggila nelle impostazioni"]),
    ("Nothing found. Press X to try other words, or the Audible ID (it starts with B0).", ["No se encontró nada. Pulsa X para probar otras palabras o el ID de Audible (empieza por B0).", "Nada encontrado. Aperte X para tentar outras palavras ou o ID da Audible (começa com B0).", "Rien trouvé. Appuyez sur X pour essayer d’autres mots, ou l’identifiant Audible (il commence par B0).", "Nichts gefunden. Drücke X für andere Wörter oder die Audible-ID (sie beginnt mit B0).", "Nessun risultato. Premi X per provare altre parole, o l’ID Audible (inizia con B0)."]),
    ("same length", ["misma duración", "mesma duração", "même durée", "gleiche Länge", "stessa durata"]),
    // Adding books, on the Switch.
    ("From a phone or computer on the same Wi-Fi.", ["Desde un móvil u ordenador en la misma red wifi.", "De um celular ou computador no mesmo Wi-Fi.", "Depuis un téléphone ou un ordinateur sur le même Wi-Fi.", "Vom Handy oder Computer im selben WLAN.", "Da un telefono o computer sulla stessa rete Wi-Fi."]),
    ("The Switch isn't on Wi-Fi. Connect it in System Settings, then come back.", ["La Switch no está conectada al wifi. Conéctala en la configuración y vuelve.", "O Switch não está no Wi-Fi. Conecte-o nas configurações e volte.", "La Switch n’est pas connectée au Wi-Fi. Connectez-la dans les paramètres, puis revenez.", "Die Switch ist nicht im WLAN. Verbinde sie in den Systemeinstellungen und komm zurück.", "La Switch non è connessa al Wi-Fi. Connettila nelle impostazioni, poi torna qui."]),
    ("Scan with your phone's camera", ["Escanéalo con la cámara del móvil", "Escaneie com a câmera do celular", "À scanner avec votre téléphone", "Mit der Handykamera scannen", "Inquadralo con il telefono"]),
    ("or open this in a browser", ["o abre esto en un navegador", "ou abra isto em um navegador", "ou ouvrez ceci dans un navigateur", "oder öffne das im Browser", "o apri questo in un browser"]),
    ("Here", ["Aquí", "Aqui", "Arrivé", "Da", "Arrivato"]),
    ("Couldn't look books up: {0}.", ["No se pudieron buscar los libros: {0}.", "Não foi possível pesquisar os livros: {0}.", "Recherche des livres impossible : {0}.", "Bücher ließen sich nicht nachschlagen: {0}.", "Impossibile cercare i libri: {0}."]),
    ("Book details: on. Titles and authors are sent to Audible (Amazon) to find narrators and descriptions.", ["Detalles: sí. Se envían títulos y autores a Audible (Amazon) para buscar narradores y descripciones.", "Detalhes: sim. Títulos e autores são enviados à Audible (Amazon) para achar narradores e descrições.", "Détails : oui. Titres et auteurs sont envoyés à Audible (Amazon) pour trouver narrateurs et descriptions.", "Buchdetails: an. Titel und Autoren gehen an Audible (Amazon), um Sprecher und Beschreibungen zu finden.", "Dettagli: sì. Titoli e autori vengono inviati ad Audible (Amazon) per trovare narratori e descrizioni."]),
    ("Book details: off. Nothing is sent to Audible unless you search yourself.", ["Detalles: no. No se envía nada a Audible salvo que busques tú.", "Detalhes: não. Nada é enviado à Audible, a menos que você mesmo busque.", "Détails : non. Rien n’est envoyé à Audible, sauf si vous cherchez vous-même.", "Buchdetails: aus. Nichts geht an Audible, außer du suchst selbst.", "Dettagli: no. Non si invia nulla ad Audible, a meno che non cerchi tu."]),
    ("Turn book details off", ["Desactivar detalles", "Desativar detalhes", "Désactiver les détails", "Buchdetails aus", "Disattiva i dettagli"]),
    ("Turn book details on", ["Activar detalles", "Ativar detalhes", "Activer les détails", "Buchdetails an", "Attiva i dettagli"]),
    // Adding books, in the browser. No straight quotes in these.
    ("Add audiobooks", ["Añadir audiolibros", "Adicionar audiolivros", "Ajouter des livres audio", "Hörbücher hinzufügen", "Aggiungi audiolibri"]),
    ("PIN on the Switch", ["PIN de la Switch", "PIN no Switch", "PIN affiché sur la Switch", "PIN auf der Switch", "PIN sulla Switch"]),
    ("Drop .m4b, .mp3 or .zip files here, or a folder of MP3s,<br>or tap to choose files", ["Suelta aquí archivos .m4b, .mp3 o .zip, o una carpeta de MP3,<br>o toca para elegir archivos", "Solte aqui arquivos .m4b, .mp3 ou .zip, ou uma pasta de MP3s,<br>ou toque para escolher arquivos", "Déposez ici des fichiers .m4b, .mp3 ou .zip, ou un dossier de MP3,<br>ou touchez pour choisir des fichiers", "Dateien (.m4b, .mp3, .zip) oder einen MP3-Ordner hier ablegen,<br>oder tippen, um Dateien zu wählen", "Trascina qui file .m4b, .mp3 o .zip, o una cartella di MP3,<br>o tocca per scegliere i file"]),
    ("Choose a folder", ["Elegir una carpeta", "Escolher uma pasta", "Choisir un dossier", "Ordner wählen", "Scegli una cartella"]),
    ("A folder of MP3s becomes one book.", ["Una carpeta de MP3 se convierte en un libro.", "Uma pasta de MP3s vira um livro.", "Un dossier de MP3 devient un seul livre.", "Ein Ordner mit MP3s wird ein Buch.", "Una cartella di MP3 diventa un libro."]),
    ("{0} ({1} files)", ["{0} ({1} archivos)", "{0} ({1} arquivos)", "{0} ({1} fichiers)", "{0} ({1} Dateien)", "{0} ({1} file)"]),
    ("Waiting", ["En espera", "Aguardando", "En attente", "Wartet", "In attesa"]),
    ("Try again", ["Reintentar", "Tentar de novo", "Réessayer", "Noch einmal", "Riprova"]),
    ("Lost the Switch. Is the upload screen still open?", ["Se perdió la conexión con la Switch. ¿Sigue abierta la pantalla de añadir libros?", "O Switch sumiu. A tela de adicionar livros ainda está aberta?", "La Switch ne répond plus. L’écran d’ajout est-il toujours ouvert ?", "Die Switch ist weg. Ist der Bildschirm zum Hinzufügen noch offen?", "La Switch non risponde. La schermata per aggiungere libri è ancora aperta?"]),
    ("Reconnecting…", ["Reconectando…", "Reconectando…", "Reconnexion…", "Neu verbinden…", "Riconnessione…"]),
    ("The upload keeps failing.", ["El envío sigue fallando.", "O envio continua falhando.", "L’envoi échoue à chaque fois.", "Das Hochladen schlägt immer wieder fehl.", "Il caricamento continua a fallire."]),
    ("The Switch said no ({0}).", ["La Switch dijo que no ({0}).", "O Switch recusou ({0}).", "La Switch a refusé ({0}).", "Die Switch hat abgelehnt ({0}).", "La Switch ha rifiutato ({0})."]),
    ("{0} of {1} MB, {2} MB/s, {3} left", ["{0} de {1} MB, {2} MB/s, quedan {3}", "{0} de {1} MB, {2} MB/s, faltam {3}", "{0} sur {1} Mo, {2} Mo/s, reste {3}", "{0} von {1} MB, {2} MB/s, noch {3}", "{0} di {1} MB, {2} MB/s, mancano {3}"]),
    ("On the Switch", ["En la Switch", "No Switch", "Sur la Switch", "Auf der Switch", "Sulla Switch"]),
    ("On the Switch. It shows up there in a moment.", ["En la Switch. Aparecerá allí en un momento.", "No Switch. Vai aparecer lá em instantes.", "Sur la Switch. Il y apparaîtra dans un instant.", "Auf der Switch. Es erscheint dort gleich.", "Sulla Switch. Comparirà tra un momento."]),
    ("Reading {0} of {1}", ["Leyendo {0} de {1}", "Lendo {0} de {1}", "Lecture de {0} sur {1}", "Lese {0} von {1}", "Lettura di {0} su {1}"]),
    ("Over 4 GB, which the SD card can’t hold in one file.", ["Más de 4 GB: la tarjeta SD no admite un archivo tan grande.", "Mais de 4 GB: o cartão SD não aceita um arquivo tão grande.", "Plus de 4 Go : la carte SD n’accepte pas un fichier si gros.", "Über 4 GB: So große Dateien fasst die SD-Karte nicht.", "Oltre 4 GB: la scheda SD non accetta un file così grande."]),
    ("No audiobooks in there.", ["Ahí no hay audiolibros.", "Não há audiolivros aí.", "Pas de livre audio là-dedans.", "Darin sind keine Hörbücher.", "Lì non ci sono audiolibri."]),
    // What the Switch answers the browser.
    ("Too many wrong PINs. Look at the Switch for a new one.", ["Demasiados PIN incorrectos. Mira el nuevo en la Switch.", "PINs errados demais. Veja o novo no Switch.", "Trop de PIN erronés. Regardez le nouveau sur la Switch.", "Zu viele falsche PINs. Auf der Switch steht eine neue.", "Troppi PIN sbagliati. Guarda quello nuovo sulla Switch."]),
    ("Wrong PIN.", ["PIN incorrecto.", "PIN errado.", "PIN erroné.", "Falsche PIN.", "PIN sbagliato."]),
    ("Only .m4b, .m4a, .mp3 and .zip files, with a plain name.", ["Solo archivos .m4b, .m4a, .mp3 y .zip, con un nombre sencillo.", "Só arquivos .m4b, .m4a, .mp3 e .zip, com um nome simples.", "Seulement des fichiers .m4b, .m4a, .mp3 et .zip, avec un nom simple.", "Nur .m4b-, .m4a-, .mp3- und .zip-Dateien mit einfachem Namen.", "Solo file .m4b, .m4a, .mp3 e .zip, con un nome semplice."]),
    ("The SD card can't hold a file over 4 GB.", ["La tarjeta SD no admite archivos de más de 4 GB.", "O cartão SD não aceita arquivos com mais de 4 GB.", "La carte SD n’accepte pas de fichier de plus de 4 Go.", "Die SD-Karte fasst keine Dateien über 4 GB.", "La scheda SD non accetta file oltre i 4 GB."]),
    ("Already on the Switch.", ["Ya está en la Switch.", "Já está no Switch.", "Déjà sur la Switch.", "Schon auf der Switch.", "È già sulla Switch."]),
    ("Not enough room on the SD card.", ["No hay espacio suficiente en la tarjeta SD.", "Não há espaço suficiente no cartão SD.", "Pas assez de place sur la carte SD.", "Nicht genug Platz auf der SD-Karte.", "Spazio insufficiente sulla scheda SD."]),
    ("Couldn't write to the SD card.", ["No se pudo escribir en la tarjeta SD.", "Não foi possível gravar no cartão SD.", "Impossible d’écrire sur la carte SD.", "Auf die SD-Karte ließ sich nicht schreiben.", "Impossibile scrivere sulla scheda SD."]),
    ("Couldn't save it to the SD card.", ["No se pudo guardar en la tarjeta SD.", "Não foi possível salvar no cartão SD.", "Impossible de l’enregistrer sur la carte SD.", "Speichern auf der SD-Karte nicht möglich.", "Impossibile salvarlo sulla scheda SD."]),
    ("This book is copy-protected, so Marlow can't play it.", ["Este libro está protegido contra copia, así que Marlow no puede reproducirlo.", "Este livro é protegido contra cópia, então o Marlow não consegue tocá-lo.", "Ce livre est protégé contre la copie, Marlow ne peut donc pas le lire.", "Dieses Buch ist kopiergeschützt, Marlow kann es nicht abspielen.", "Questo libro è protetto da copia, quindi Marlow non può riprodurlo."]),
    ("There are several books in this zip. Add them one by one.", ["Hay varios libros en este zip. Añádelos uno a uno.", "Há vários livros neste zip. Adicione um de cada vez.", "Il y a plusieurs livres dans ce zip. Ajoutez-les un par un.", "In diesem Zip sind mehrere Bücher. Füge sie einzeln hinzu.", "In questo zip ci sono più libri. Aggiungili uno alla volta."]),
    ("This isn't an audiobook Marlow can play.", ["Marlow no puede reproducir este archivo.", "O Marlow não consegue tocar este arquivo.", "Marlow ne peut pas lire ce fichier.", "Diese Datei kann Marlow nicht abspielen.", "Marlow non può riprodurre questo file."]),
];
