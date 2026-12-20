# Reflog: la vista al posto del grafo e il pannello a destra (reflog.rs,
# view/reflog_view.rs). $action: l'azione come la chiama il motore (commit, reset, ...).

reflog-action = { $action ->
    [commit] Commit
    [amend] Amend
    [merge] Merge
    [checkout] Checkout
    [reset] Reset
    [rebase] Rebase
    [pull] Pull
    [cherry-pick] Cherry-pick
    [revert] Revert
    [branch] Branch
    [clone] Clone
    [fetch] Fetch
    [push] Push
    [stash] Stash
    [undo] Annulla
    [redo] Ripeti
   *[other] Altro
}
reflog-date-unknown = Data sconosciuta
reflog-date-utc = { $date } (UTC)
reflog-title = Reflog di { $name }
reflog-count = { $n ->
    [one] 1 voce
   *[other] { $n } voci
}
reflog-count-more = { $n } voci caricate, altre sotto
reflog-intro = Ogni posizione presa da { $name }, dalla più recente, anche quelle date dal terminale o da altri strumenti. Qui si ritrova e si recupera un commit che nessun branch tiene più.
reflog-close = Chiudi
reflog-close-hint = Torna al grafo (Esc)
reflog-refresh = Aggiorna
reflog-refresh-hint = Rileggi il reflog
reflog-error = Impossibile leggere il reflog: { $error }
reflog-loading = Lettura del reflog…
reflog-empty = Nessuna voce: git non tiene un reflog per { $name }.
reflog-empty-hint = Un tag, un branch senza commit o un reflog scaduto non ne hanno; un branch eliminato perde il suo reflog (i suoi commit possono essere ancora in quello di HEAD).
reflog-more = Carica altri
reflog-more-hint = Leggi le { $n } voci successive, più vecchie
reflog-more-loading = Lettura delle voci più vecchie…
reflog-off-ref = su nessun branch
reflog-off-ref-hint = Nessun branch, tag o branch remoto tiene questo commit: la garbage collection di git lo elimina quando la voce del reflog scade (di norma dopo 30 giorni). Crea un branch qui per tenerlo.
reflog-on-ref = Il suo commit è su un branch, un tag o un branch remoto.
reflog-off-ref-long = Nessun branch tiene più questo commit: può andare perso alla prossima garbage collection.
reflog-pick = Seleziona una voce per vederne il commit
reflog-field-selector = Voce
reflog-field-id = Commit
reflog-field-previous = Prima
reflog-field-date = Spostato
reflog-field-message = Messaggio
reflog-previous-none = (il ref è stato creato qui)
reflog-commit-loading = Lettura del commit…
reflog-commit-error = Impossibile leggere il commit: { $error }
reflog-retry = Riprova
reflog-new-branch = Crea un branch qui…
reflog-new-branch-hint = Un nuovo branch su { $id }: il commit resta tenuto da un branch
reflog-reset-other = Reset di «{ $branch }» a qui…
reflog-reset-not-current = Solo il branch corrente si può resettare: «{ $branch }» non è in checkout, fai prima il checkout
