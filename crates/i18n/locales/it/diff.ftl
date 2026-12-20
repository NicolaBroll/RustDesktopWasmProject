# Diff view and staging of hunks and lines (diff.rs, diff_view.rs, lines.rs).

diff-submodule-badge = [sottomodulo]
diff-note-mode = modo { $old } -> { $new }
diff-note-new-file = nuovo file, modo { $mode }
diff-note-deleted-file = file eliminato, modo { $mode }
diff-note-submodule = sottomodulo: il diff mostra il commit a cui punta
diff-reason-unmerged = file in conflitto: il diff non è disponibile finché il conflitto non è risolto
diff-reason-binary = file binario: il contenuto non si mostra
diff-reason-exact-rename = rinomina esatta: contenuto invariato
diff-reason-exact-copy = copia esatta: contenuto invariato
diff-reason-empty-file = file vuoto
diff-reason-empty-file-deleted = file vuoto eliminato
diff-reason-mode-only = solo cambio di modo: contenuto invariato
diff-reason-no-change = nessuna modifica al contenuto
diff-loading = Caricamento del diff di { $path }…
diff-retry = Riprova
diff-empty-worktree = Nessuna differenza rispetto all'indice. Un file non tracciato non ha diff finché non è in stage: dopo lo stage il contenuto compare tra le modifiche in stage.
diff-empty = Nessuna differenza per questo file.
diff-back = < Grafo
diff-back-hint = Chiudi il diff e torna al grafo (Esc)
diff-back-backups = < Backup
diff-back-backups-hint = Chiudi il diff e torna ai backup (Esc)
diff-in-commit = nel commit { $id }
diff-unstaged = non in stage
diff-unstaged-hint = Modifiche nel worktree rispetto all'indice
diff-staged = in stage
diff-staged-hint = Modifiche nell'indice rispetto all'ultimo commit (HEAD)
diff-partial-unavailable = Stage per hunk e per riga non disponibile
diff-stage-selected = Metti in stage le righe ({ $n })
diff-unstage-selected = Togli dallo stage le righe ({ $n })
diff-stage-selected-hint = Mette in stage solo le righe selezionate; il resto del file resta fuori
diff-unstage-selected-hint = Toglie dallo stage solo le righe selezionate; il worktree non cambia
diff-no-lines-selected = Nessuna riga selezionata: clic su una riga + o - per selezionarla, Maiusc+clic per un intervallo, trascina per più righe
diff-select-lines-hint = Clicca le righe per selezionarle
diff-wait-write = Attendi la fine della scrittura in corso
diff-clear = Deseleziona
diff-clear-hint = Deseleziona tutte le righe (Esc)
diff-stage-hunk = Metti in stage l'hunk
diff-unstage-hunk = Togli dallo stage l'hunk
diff-stage-hunk-hint = Mette in stage tutte le righe cambiate di questo hunk
diff-unstage-hunk-hint = Toglie dallo stage tutte le righe cambiate di questo hunk; il worktree non cambia
diff-discard-hunk = Scarta hunk…
diff-discard-hunk-hint = Scarta dal worktree le righe cambiate di questo hunk, dopo una conferma; viene tenuto un backup del file
diff-discard-selected = Scarta righe… ({ $n })
diff-discard-selected-hint = Scarta dal worktree le righe selezionate (tornano alla versione in stage), dopo una conferma; viene tenuto un backup del file
diff-discard-not-modified = Solo le righe di un file modificato si possono scartare una per una (non un file nuovo, eliminato o rinominato): scarta l'intero file dalla lista delle modifiche
diff-line-cut = {" "}… (altri { $n } caratteri)
diff-lines-type-changed = il file ha cambiato tipo (ad esempio da file a link): le righe non si possono scegliere, si sposta solo il file intero dall'area di stage
diff-lines-label-stage-hunk = Stage dell'hunk { $hunk } di { $path }
diff-lines-label-unstage-hunk = Unstage dell'hunk { $hunk } di { $path }
diff-lines-label-stage-lines = { $n ->
    [one] Stage di 1 riga di { $path }
   *[other] Stage di { $n } righe di { $path }
}
diff-lines-label-unstage-lines = { $n ->
    [one] Unstage di 1 riga di { $path }
   *[other] Unstage di { $n } righe di { $path }
}
diff-unified-hint = Vista unificata: righe vecchie e nuove una sotto l'altra
diff-split-hint = Vista affiancata: il file vecchio a sinistra, il nuovo a destra
diff-split-lines-hint = Per mettere in stage singole righe passa alla vista unificata
diff-in-range = da { $from } a { $to }
diff-options-hint = Opzioni del diff: spazi e righe di contesto
diff-options-ignore-change = Ignora le modifiche agli spazi
diff-options-ignore-change-hint = Nasconde le righe in cui cambia solo la quantità di spazi, come una nuova indentazione (git diff -b). Finché è attiva, hunk e righe non si possono mettere in stage, togliere dallo stage o scartare.
diff-options-ignore-all = Ignora tutti gli spazi
diff-options-ignore-all-hint = Nasconde le righe che differiscono solo per gli spazi, anche dove non ce n'erano (git diff -w). Finché è attiva, hunk e righe non si possono mettere in stage, togliere dallo stage o scartare.
diff-options-context = Righe di contesto
diff-options-context-lines = { $n } righe
diff-options-context-all = File intero
diff-whitespace-ignored = Spazi ignorati
diff-whitespace-ignored-hint = Questo diff nasconde le modifiche agli spazi: non è la modifica intera. Mostra di nuovo gli spazi dal menu delle opzioni del diff.
diff-whitespace-no-stage = Gli spazi sono ignorati: mostra gli spazi per lo stage per hunk o per riga
diff-whitespace-no-unstage = Gli spazi sono ignorati: mostra gli spazi per togliere dallo stage per hunk o per riga
diff-whitespace-no-discard = Gli spazi sono ignorati: mostra gli spazi per scartare per hunk o per riga
diff-empty-whitespace = Nessuna differenza da mostrare per questo file finché gli spazi sono ignorati. Se sono cambiati solo gli spazi, mostra gli spazi dalle opzioni del diff per vederli.
diff-empty-worktree-whitespace = Nessuna differenza rispetto all'indice da mostrare finché gli spazi sono ignorati. Se nel file sono cambiati solo gli spazi, mostra gli spazi dalle opzioni del diff per vederli. Un file non tracciato non ha diff finché non è in stage.
diff-back-reflog = < Reflog
diff-back-reflog-hint = Chiudi il diff e torna al reflog (Esc)
