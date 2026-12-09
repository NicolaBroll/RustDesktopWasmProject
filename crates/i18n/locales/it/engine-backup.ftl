engine-backup-not-a-backup = `{ $name }` non è un backup: si possono eliminare solo i ref sotto `refs/project/backup/` con un nome valido, niente eliminato
engine-backup-refs-empty = `refs` è vuoto: indicare almeno un backup
engine-backup-refs-duplicate = `{ $name }` compare due volte in `refs`
engine-backup-id-hex = l'id di un backup è quello completo ({ $len } cifre esadecimali, come lo dà `backup.list`), non `{ $value }`
engine-backup-days = `older_than_days` deve essere almeno 1, non { $value }
engine-backup-selector = indicare esattamente uno fra `refs` (i backup da eliminare) e `older_than_days`
engine-backup-in-journal = { $refs }: il giornale delle operazioni li nomina ancora (`edit.undo`/`edit.redo` possono averne bisogno), niente eliminato
engine-backup-moved = `{ $name }` è cambiato da quando è stato elencato (era { $expected }, ora { $now }): niente eliminato. Rileggere l'elenco dei backup
engine-backup-gone = `{ $name }` (era { $expected }) non esiste più: niente eliminato. Rileggere l'elenco dei backup
engine-backup-delete-confirm = elimina per sempre { $n ->
    [one] 1 backup
   *[other] { $n } backup
} ({ $refs }); { $lost ->
    [0] tutti i loro commit (e tag) sono anche su un branch, un tag o un branch remoto
    [one] 1 di essi tiene commit (o messaggio e firma di un tag annotato) che non sono su nessun branch, tag o branch remoto: quando la garbage collection di git li rimuove sono persi
   *[other] { $lost } di essi tengono commit (o messaggio e firma di un tag annotato) che non sono su nessun branch, tag o branch remoto: quando la garbage collection di git li rimuove sono persi
}{ $kept ->
    [0] {""}
   *[other] . { $kept } tenuti perché il giornale delle operazioni o l'operazione in corso li nomina
}. Si controlla solo il giornale di questa sessione: l'annulla di un'altra finestra o di un altro programma su questo repository può averne ancora bisogno
engine-backup-deleted-note = { $n ->
    [0] nessun backup eliminato
    [one] 1 backup eliminato
   *[other] { $n } backup eliminati
}. I commit restano nel repository fino alla garbage collection di git, quindi per un po' i loro id funzionano ancora (per esempio con `branch.create`), ma non è garantito
engine-backup-still-there = git ha dato i backup per eliminati, ma { $refs } ci sono ancora: rileggere l'elenco dei backup
engine-backup-in-operation = { $refs }: l'operazione in corso (un rebase o un merge squash fermo su un conflitto) li nomina, il suo continua li registra per l'annulla: niente eliminato. Concluderla o interromperla prima
engine-backup-expected-with-refs = `expected` va solo con `older_than_days`: con `refs` ogni backup ha già il suo id
engine-backup-expected-required = con `older_than_days` e `"confirm": true` indicare anche `expected`: i backup elencati nella conferma (`{"{"}"ref", "id"{"}"}`, come li dà l'errore senza `confirm`)
engine-backup-set-changed = i backup abbastanza vecchi non sono più quelli elencati nella conferma (ora { $n }): niente eliminato. Chiedere di nuovo senza `confirm`
engine-backup-record-unreadable = il record di un'operazione in corso `{ $path }` non si può leggere ({ $error }): i backup che può nominare sono sconosciuti, quindi i backup non sono né elencati né eliminati. Concludere o interrompere quell'operazione (nel suo worktree), o rimuovere il file se lì non c'è nessuna operazione in corso
