# Ripristino di un file com'è in un commit, o prima di esso (restore.rs, view/tree_view.rs).

restore-this = Ripristina questa versione…
restore-before = Ripristina la versione prima di questo commit…
restore-this-hint = Scrive { $path } nella working tree com'è nel commit { $id } (l'indice non cambia); prima chiede
restore-before-hint = Scrive { $path } nella working tree com'era prima del commit { $id }, nel suo primo genitore (l'indice non cambia); prima chiede
restore-off-deleted = Questo commit ha eliminato il file: qui non ce n'è una versione (ripristina la versione prima di questo commit)
restore-off-added = Questo commit ha aggiunto il file: non c'è una versione precedente
restore-off-copied = Questo commit ha creato il file come copia: non c'è una versione precedente in questo percorso
restore-off-submodule = Un submodule: ripristinalo dentro il submodule
restore-label = Ripristino di { $path }
restore-title = Ripristinare { $path } com'è nel commit { $id }?
restore-title-before = Ripristinare { $path } com'era prima del commit { $id }?
restore-body = L'indice non cambia: metti il file in stage per includerlo nel commit. I backup sono elencati da «Backup…» nel menu File.
restore-button = Ripristina
restore-refused = Niente scritto:
restore-close = Chiudi
restore-done = { $path } ripristinato com'è nel commit { $id }, solo nella working tree (mettilo in stage per includerlo nel commit)
restore-done-before = { $path } ripristinato com'era prima del commit { $id }, solo nella working tree (mettilo in stage per includerlo nel commit)
restore-status-not-reread = File ripristinato, ma lo stato non si rilegge: { $reason }
restore-off-root = Il primo commit: non c'è una versione precedente
