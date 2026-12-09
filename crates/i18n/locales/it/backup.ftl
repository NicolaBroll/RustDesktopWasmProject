# Backup: la vista al posto del grafo, il pannello a destra, le finestre (backup.rs,
# view/backup_view.rs). $kind: il tipo come lo chiama il motore (amend, push-delete, ...).

backup-kind = { $kind ->
    [amend] Amend
    [undo] Annulla
    [redo] Ripeti
    [index] Versioni in stage
    [discard] Modifiche scartate
    [clean] File non tracciati eliminati
    [ignore] File di ignore
    [reset] Reset
    [stash] Stash eliminato
    [pull] Pull
    [push] Push forzato
    [push-delete] Ref remoto eliminato
    [prune] Branch remoti potati
    [merge] Merge
    [merge-abort] Merge annullato
    [cherry-pick] Cherry-pick
    [cherry-pick-abort] Cherry-pick annullato
    [revert] Revert
    [revert-abort] Revert annullato
    [rebase] Rebase
    [rebase-abort] Rebase annullato
    [conflict] Conflitto risolto
    [detached] HEAD staccato lasciato
    [delete] Branch eliminato
    [tag-delete] Tag eliminato
    [remote] Remote rimosso
    [worktree] Worktree rimosso
    [submodule] Submodule
   *[other] Altro
}
backup-kind-hint = { $kind ->
    [amend] Il commit sostituito da un amend
    [undo] Commit che un annullamento ha lasciato senza branch
    [redo] Commit che un ripristino ha lasciato senza branch (o lo stash eliminato da un ripristino)
    [index] Versioni in stage presenti solo nell'indice, salvate prima di aggiungere o togliere dallo stage sopra di esse
    [discard] Le modifiche scartate con «Scarta»
    [clean] I file non tracciati eliminati con «Elimina»
    [ignore] Il file di ignore prima della modifica
    [reset] Le modifiche locali scartate da un reset hard
    [stash] Uno stash eliminato o estratto con pop
    [pull] Il branch prima di un pull
    [push] Il branch remoto prima di un push forzato
    [push-delete] Un branch o un tag eliminato sul remote
    [prune] Branch remoti rimossi da un fetch con prune
    [merge] Il branch prima di un merge
    [merge-abort] Indice e working tree prima dell'annullamento di un merge
    [cherry-pick] Il branch prima di un cherry-pick
    [cherry-pick-abort] Indice e working tree prima dell'annullamento di un cherry-pick
    [revert] Il branch prima di un revert
    [revert-abort] Indice e working tree prima dell'annullamento di un revert
    [rebase] Il branch prima di un rebase
    [rebase-abort] Indice e working tree prima dell'annullamento di un rebase
    [conflict] Un file prima della risoluzione del suo conflitto
    [detached] Commit di un HEAD staccato lasciati da un checkout
    [delete] Un branch eliminato
    [tag-delete] Un tag eliminato
    [remote] I branch remoti di un remote rimosso
    [worktree] L'HEAD staccato di un worktree rimosso
    [submodule] L'HEAD di un submodule prima di un aggiornamento
   *[other] Un ref sotto refs/project/backup/ che l'app non ha scritto
}
backup-date-unknown = Data sconosciuta
backup-date-utc = { $date } (UTC)
backup-held-elsewhere = Il suo commit è anche su un branch, un tag o un branch remoto.
backup-held-elsewhere-hint = Eliminare il backup non fa perdere nulla: il commit resta su quel branch, tag o branch remoto
backup-only-here = Solo questo backup conserva il suo commit.
backup-only-here-hint = Nessun branch, tag o branch remoto ha questo commit: eliminato il backup, la garbage collection di git lo rimuove per sempre
backup-in-journal = «Annulla» o «Ripeti» potrebbero ancora servirsene: per ora non si può eliminare.
backup-in-journal-hint = Un'operazione del registro nomina questo backup: «Annulla» o «Ripeti» lo userebbero. Si potrà eliminare quando quell'operazione non sarà più nel registro (per esempio dopo il riavvio dell'app)
backup-stash-like-hint = Ha la forma di uno stash: si può applicare al working tree
backup-apply-name = Backup { $id }
backup-deleted-none = Nessun backup ha più di { $days } giorni
backup-deleted-kept = { $n ->
    [one] ; 1 tenuto perché «Annulla», «Ripeti» o l'operazione in corso potrebbero servirsene
   *[other] ; { $n } tenuti perché «Annulla», «Ripeti» o l'operazione in corso potrebbero servirsene
}
backup-delete-check-label = Verifica prima di eliminare i backup
backup-delete-label = Eliminazione dei backup
backup-delete-none = Seleziona i backup da eliminare
backup-delete-in-journal = { $n ->
    [one] 1 dei backup selezionati è ancora nominato dal registro («Annulla» o «Ripeti» potrebbero servirsene): per ora non si può eliminare
   *[other] { $n } dei backup selezionati sono ancora nominati dal registro («Annulla» o «Ripeti» potrebbero servirsene): per ora non si possono eliminare
}
backup-intro = Copie salvate dall'app prima di un'operazione che poteva far perdere lavoro. Selezionane una per vedere cosa contiene; Ctrl+clic ne seleziona altre.
backup-list-error = Impossibile leggere i backup: { $error }
backup-loading = Lettura dei backup…
backup-none = Nessun backup: in questo repository l'app non ha avuto bisogno di salvarne.
backup-close = Chiudi
backup-close-hint = Torna al grafo (Esc)
backup-title = Backup
backup-count = { $n ->
    [one] 1 backup
   *[other] { $n } backup
}
backup-delete-old = Elimina quelli più vecchi di { $days } giorni… ({ $n })
backup-delete-old-hint = Elimina tutti i backup salvati più di { $days } giorni fa, dopo una conferma che dice cosa si perde
backup-delete-old-hint-kept = Elimina tutti i backup salvati più di { $days } giorni fa, dopo una conferma che dice cosa si perde; { $kept } tenuti perché «Annulla», «Ripeti» o l'operazione in corso potrebbero servirsene
backup-delete-old-none = Nessun backup ha più di { $days } giorni
backup-refresh = Aggiorna
backup-refresh-hint = Rileggi i backup
backup-no-subject = (senza oggetto)
backup-badge-held = su un branch
backup-badge-journal = serve ad Annulla
backup-badge-stash-like = applicabile
backup-pick = Seleziona un backup per vedere cosa contiene
backup-field-ref = Ref
backup-field-id = Commit
backup-field-saved = Salvato
backup-commit-loading = Lettura del commit…
backup-commit-error = Impossibile leggere il commit del backup: { $error }
backup-retry = Riprova
backup-new-branch = Crea un branch qui…
backup-new-branch-hint = Un nuovo branch su { $id }: quello che il backup contiene è tenuto da un branch
backup-apply = Applica al working tree…
backup-apply-hint = Rimette nei file le modifiche salvate in questo backup, come quando si applica uno stash; il backup resta
backup-delete = Elimina…
backup-delete-selected = Elimina { $n } backup…
backup-delete-hint = Elimina i backup selezionati, dopo una conferma che dice cosa si perde
backup-apply-title = Applicare questo backup al working tree?
backup-apply-body = Le modifiche salvate nel backup «{ $kind }» del { $date } ({ $id }) tornano nei file, come quando si applica uno stash. Il backup resta nell'elenco.
backup-apply-note = git rifiuta se ci sono modifiche locali o file non tracciati di mezzo; i conflitti restano nei file da risolvere. «Annulla» non lo annulla.
backup-apply-restore-index = Ripristina anche le modifiche in stage
backup-apply-restore-index-hint = Quello che era in stage quando il backup è stato salvato torna in stage (git stash apply --index)
backup-apply-button = Applica
backup-delete-title = { $n ->
    [one] Eliminare per sempre questo backup?
   *[other] Eliminare per sempre { $n } backup?
}
backup-delete-old-title = Eliminare i backup più vecchi di { $days } giorni?
backup-delete-what-happens = Cosa succede:
backup-delete-forever = «Annulla» non riporta indietro un backup eliminato. I suoi commit restano nel repository solo fino alla garbage collection di git: copia prima un id se potrebbe servirti.
backup-delete-confirm = Elimina
backup-delete-refused-title = Nulla eliminato
backup-delete-refused-note = L'elenco viene riletto.
backup-dialog-close = Chiudi
backup-in-operation = L'operazione in corso (un rebase o un merge squash fermo su un conflitto) ne ha ancora bisogno: per ora non si può eliminare.
backup-in-operation-hint = Il rebase o merge squash in corso nomina questo backup: il suo «Continua» lo registra per «Annulla», e se il risultato non è quello atteso è la via per tornare indietro. Si potrà eliminare quando l'operazione sarà conclusa o interrotta
backup-badge-operation = in corso
backup-delete-in-operation = { $n ->
    [one] 1 dei backup selezionati appartiene all'operazione in corso (rebase o merge squash): non si può eliminare finché non è conclusa o interrotta
   *[other] { $n } dei backup selezionati appartengono all'operazione in corso (rebase o merge squash): non si possono eliminare finché non è conclusa o interrotta
}
backup-delete-no-list = Il controllo non ha detto quali backup eliminerebbe: niente eliminato. Riprovare
