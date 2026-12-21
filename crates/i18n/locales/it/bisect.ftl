# Bisect (S70): the commit menu, the start dialog, the operation panel and the graph's marks
# (bisect.rs, view/bisect_view.rs). $term: the bisect's word for good or bad (good/bad
# translated, or the terms of a bisect started from the terminal: old/new...); $id: a short id.

bisect-word-good = buono
bisect-word-bad = difettoso
bisect-word-skip = saltato
bisect-good = Buono
bisect-bad = Difettoso
bisect-skip = Salta
bisect-good-term = «{ $term }» (buono)
bisect-bad-term = «{ $term }» (difettoso)
bisect-good-hint = { $id } non ha il problema: segnalo { $term } e prova il commit successivo
bisect-bad-hint = { $id } ha il problema: segnalo { $term } e prova il commit successivo
bisect-skip-hint = { $id } non si può provare (non compila, ...): saltalo e provane un altro
bisect-end = Termina bisect
bisect-end-hint = Riporta HEAD su { $start }, dove è iniziato il bisect. I commit segnati durante il bisect che nessun branch o tag tiene vengono prima salvati in un backup
bisect-title = Bisect in corso
bisect-read-error = Non è stato possibile leggere il bisect: { $error }
bisect-not-reloaded = non è stato possibile rileggere il bisect: { $error }
bisect-need-bad = Segna un commit { $term } (uno che ha il problema).
bisect-need-good = Segna un commit { $term } (uno senza il problema).
bisect-remaining = { $n ->
    [one] Dopo questa resta 1 revisione da provare
   *[other] Dopo questa restano { $n } revisioni da provare
} (circa { $steps ->
    [one] 1 passo
   *[other] { $steps } passi
}).
bisect-found = { $id } è il primo commit { $term }.
bisect-only-skipped = Restano solo commit saltati: il primo commit difettoso è uno di questi { $n }:
bisect-current-label = Commit da provare:
bisect-counts = Commit buoni: { $good } · saltati: { $skipped }
bisect-select-hint = Seleziona { $id } nel grafo
bisect-terms = Questo bisect è stato avviato da terminale con termini propri: «{ $good }» per buono, «{ $bad }» per difettoso.
bisect-no-checkout = Avviato con --no-checkout: HEAD non si sposta, il commit da provare è in BISECT_HEAD.
bisect-first-parent = Si seguono solo i primi genitori (--first-parent).
bisect-paths = Limitato a: { $paths }
bisect-start-commit = commit { $id }
bisect-label-current = da provare
bisect-label-first-bad = primo { $term }
bisect-start-label = Avvio del bisect
bisect-mark-label = { $id } segnato come { $mark }
bisect-reset-label = Fine del bisect
bisect-started = Bisect avviato. { $progress }
bisect-marked = { $id } segnato { $mark }. { $progress }
bisect-step-done = Passo del bisect fatto
bisect-reset-done = Bisect terminato: di nuovo su { $back }
bisect-reset-found = Bisect terminato: di nuovo su { $back }. Il primo commit difettoso era { $id }
bisect-refused-title = Passo del bisect rifiutato
bisect-refused = { $what } rifiutato: { $error }
bisect-menu-start-bad = Bisect: parti da qui come difettoso…
bisect-menu-start-good = Bisect: parti da qui come buono…
bisect-menu-start-bad-hint = { $id } ha il problema: scegli un commit senza, poi segna i commit che l'app estrae finché si trova il primo difettoso
bisect-menu-start-good-hint = { $id } non ha il problema: scegli un commit che ce l'ha (HEAD se non indicato), poi segna i commit che l'app estrae
bisect-menu-operation = È in corso un'operazione (merge, rebase, bisect...): prima finiscila
bisect-menu-unborn = Il branch non ha ancora commit
bisect-menu-mark = Bisect: segna come { $mark }
bisect-menu-mark-hint = Segna { $id } come { $mark } nel bisect in corso
bisect-dialog-title = Avvia un bisect
bisect-dialog-bad-text = «{ $what }» ha il problema (difettoso). L'app estrae i commit in mezzo, uno alla volta, e tu segni ciascuno buono o difettoso finché si trova il primo commit difettoso.
bisect-dialog-good-text = «{ $what }» non ha il problema (buono). L'app estrae i commit in mezzo, uno alla volta, e tu segni ciascuno buono o difettoso finché si trova il primo commit difettoso.
bisect-dialog-good-field = Un commit senza il problema (buono):
bisect-dialog-bad-field = Un commit con il problema (difettoso):
bisect-dialog-good-hint = tag, branch o id del commit
bisect-dialog-bad-hint = HEAD, tag, branch o id del commit
bisect-dialog-pick = Ref…
bisect-dialog-note = Si possono indicare più commit buoni, separati da spazi. Le modifiche locali restano come sono; un checkout che le sovrascriverebbe viene rifiutato.
bisect-start-button = Avvia bisect
