# File a una revisione (S69): `repo.tree`, `file.show`, `file.restore`.
engine-file-missing-at = `{ $path }` non esiste nel commit `{ $rev }`
engine-file-not-a-folder = `{ $path }` non è una cartella nel commit `{ $rev }`
engine-file-not-a-file = `{ $path }` è { $kind ->
    [dir] una cartella
   *[submodule] un sottomodulo
} nel commit `{ $rev }`, non un file
engine-file-show-too-large = `max_bytes` è al massimo { $max } (16 MiB), non { $value }
engine-file-restore-confirm = `{ $path }` sarà scritto com'è nel commit { $rev }, solo nel worktree (l'indice non cambia). { $local ->
    [modified] Le modifiche locali del file saranno prima salvate in un backup (`refs/project/backup/discard-...`)
    [untracked] Il file non tracciato in quel percorso sarà prima salvato in un backup (`refs/project/backup/discard-...`)
    [absent] Il file ora non è nel worktree: sarà creato
   *[clean] Non ha modifiche locali: non si perde niente (la versione attuale è in HEAD)
}
engine-file-restore-changed = `{ $path }` è cambiato dalla conferma (era { $confirmed }, ora è { $now }): niente scritto, confermare di nuovo
engine-file-restore-unmerged = `{ $path }` ha un conflitto: risolverlo (`conflict.resolve`) prima di ripristinarlo, niente scritto
engine-file-restore-submodule-here = `{ $path }` è (o è dentro) un sottomodulo nel worktree: niente scritto, ripristinarlo dentro il sottomodulo
engine-file-restore-hidden = `{ $path }` ha il flag `--assume-unchanged` o `--skip-worktree` (sparse checkout): git non guarda il suo file nel worktree, quindi le sue modifiche non si potrebbero salvare. Niente scritto: togliere prima il flag
engine-file-restore-not-a-file = nel worktree `{ $path }` non è un file normale o un link (un file speciale): niente scritto
engine-file-restore-unreadable = `{ $path }` non si legge nel worktree ({ $error }): niente scritto
engine-file-restore-moved = `{ $path }` è cambiato mentre veniva salvato (un altro programma?): niente scritto, riprovare
engine-file-restore-backup-incomplete = il backup (`{ $backup }`) non ha il contenuto attuale di `{ $path }`: niente scritto, riprovare
engine-file-restore-backup-saved = il file prima del ripristino è salvato in `{ $backup }`
engine-file-restore-not-as-expected = dopo il ripristino `{ $path }` non è quello che git avrebbe dovuto scrivere (un altro programma, o un filtro?)
engine-file-restore-index-moved = la voce dell'indice di `{ $path }` è cambiata durante il ripristino (un altro processo git?)
engine-file-restore-write-failed = `{ $path }` non si scrive ({ $error }): il file è com'era
engine-file-restore-git-dir = `{ $path }` è dentro una cartella `.git`: git non ci scrive mai da un commit, niente scritto
engine-file-restore-bad-name = `{ $path }` ha una barra rovesciata, un carattere di controllo o (su Windows) un `:` in un nome: scritto così potrebbe finire fuori dal repository, niente scritto
