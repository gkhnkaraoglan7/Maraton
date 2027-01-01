# MARATON Terminal ve İşletim Sistemi

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge Faz 10 Terminal & Operating System Intelligence durumunu yansıtır. Kod ve test ayrı, canlı doğrulama ayrıdır. Canlı testte proje dosya araçları kullanıldı. Bu rapor, bütün terminal/host komutlarının canlı doğrulandığını kanıtlamıyor. Faz 10 `live_verified` kapanışı yapılmadı. Faz 8 `accepted` veya `live_verified` değildir. Faz 11 gerçek Firefox + Qwen döngüsü denendi; `live_verified` değildir. Faz 12 GUI henüz başlatılmadı.

## Amaç

Qwen hedefi anlar, yapılandırılmış araç çağrısı üretir ve sonucu değerlendirir. Core kararı doğrular, Registry/şema/Policy kontrolünü uygular ve Gateway üzerinden Executor'ı çalıştırır. Python sabit komut yönlendirmesi karar merkezi değildir.

## Terminal Execution Engine

Komut modeli serbest shell metni değildir:

- `executable`
- `argv`
- `working_directory`
- `environment`
- `timeout`
- `output_limit`
- `operation_id`

Çalıştırma doğrudan executable + argv iledir. `sh -c`, `bash -c` ve shell birleştirmesi yoktur.

Yakalananlar: stdout, stderr, exit code, süre, pid, timeout, cancellation, kesilme bayrakları, hata kategorisi, termination durumu.

Timeout veya iptalde süreç grubuna önce `SIGTERM`, gerekirse `SIGKILL` gönderilir. Süreç hâlâ duruyorsa sonuç `uncertain` / `termination_uncertain` olur; çalışıyormuş gibi gizlenmez.

stdout/stderr belleğe sınırsız alınmaz. Limit aşılırsa çıktı kesilir ve `stdout_truncated` / `stderr_truncated` true olur.

## İlk komut kapsamı

Gözlem allowlist: `pwd`, `ls`, `cat`, `find`, `stat`, `file`, `which`, `whereis`, `uname`, `whoami`, `id`, `date`, `df`, `free`, `uptime`, `ps`, `lscpu`, `lsblk`, `ip`, `ss`.

`ls`/`cat`/`find`/`stat`/`file` yol argümanları proje köküne bağlanır. `find` için varsayılan `-maxdepth 8` uygulanır; `-exec` ve silme bayrakları reddedilir. `ip` değiştirici alt komutları reddedilir.

Executable yalnızca güvenilir sistem dizinlerinden çözülür. Canonical hedef `/usr/bin`, `/bin`, `/usr/sbin`, `/sbin`, `/usr/lib`, `/lib` gibi sistem öneklerinde kalmalıdır. Kullanıcı `PATH` değerine güvenilmez. Komut yoksa sahte çıktı üretilmez.

## Dosya araçları

- `fs.list_directory`
- `fs.read_file`
- `fs.file_metadata`
- `fs.search_files`
- `fs.create_directory`
- `fs.write_file`
- `fs.move_file`
- `fs.copy_file`
- `fs.delete_file`

Kapsam Core bellek/proje köküdür. Proje kökü `/` üzerinden bileşen bileşen `openat2` ile açılır; kök açılışında symlink takip edilmez ve `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS` kullanılır. Kökün kendisi mount noktası olabilir. Kök descriptor'ından sonraki alt yollar ek olarak `RESOLVE_NO_XDEV` ile çözülür; nested veya bind mount geçişi `mount_crossing` ile reddedilir. Kontrol ve gerçek işlem aynı dirfd zincirine bağlıdır. Traversal, symlink ve kök dışına çıkış reddedilir. Regular file için `fstat` `st_nlink > 1` ise `fs.read_file` ve `fs.copy_file` kaynağı `hardlink_rejected` döner; hedef inode canonical path ile tahmin edilmez. `fs.file_metadata` `nlink` ve `hardlink_risk` bildirir. Yazma geçici dosya + `renameat2` ile yapılır. Binary dosya metin gibi okunmaz. Büyük dosya sınırlı okunur. `fs.write_file` `preview=true` ile diff üretir. `fs.copy_file`, `fs.move_file` ve `fs.create_directory` aynı politika önizlemesini kullanır. `project_change` için `preview_required` açıktır; aynı görev, araç ve argüman hash'i için başarılı önizleme olmadan mutasyon `preview_required` ile reddedilir. Yazma araçları varsayılan kapalıdır; oturum `--grant-tool` ile açılabilir. Silme `destructive` sınıftadır ve varsayılan deny korunur. `openat2` yoksa veya platform Linux değilse işlem güvenli olmayan yola düşmez; açık hata döner.

Terminal komutları hâlâ doğrulanmış yol metnini child sürece verir. Bu, dosya araçlarındaki dirfd korumasının yerine geçmez. Hard link reddi proje içindeki birden fazla adlı regular file'ı da kapsar; bu güvenli varsayılandır.

## Süreç, uygulama, paket

Süreç gözlemi: `process.list`, `process.detail`, `process.status`, `process.resources`, `process.exists`.

Kapalı yüksek risk: `process.kill`, `service.change`, paket kurulum/kaldırma, sistem yapılandırması, sudo/root.

Uygulama keşfi PATH ve desktop entry tarar. Bulunamazsa `application_not_found` döner. GUI ile uygulama açılmaz.

`package.inspect` / `dependency.inspect` okur. `package.preview` ve `config.preview` kurulumu veya yapılandırmayı uygulamaz.

## Policy ve verification

Bütün araçlar Registry'dedir: input/output schema, permissions, risk_level, timeout, idempotency_behavior, enabled. Kayıt varsayılan kapalıdır; güvenli gözlem araçları açıkça etkinleştirilir.

Policy Engine tek karar merkezidir. Model risk belirleyemez, izin ekleyemez, onay üretemez, araç açamaz, Gateway'i atlayamaz.

Execution audit ve idempotency Faz 9 deposunu kullanır. Tool sonucu `verified_success` üretmez. Command Evidence yalnızca gerçek `terminal.run` yürütmesi ve audit eşleşmesinden üretilir. Komut çalışmadıysa doğrulama `NotImplemented` kalır.

## Durum

| Alan | Kod | Test | Canlı doğrulama |
| --- | --- | --- | --- |
| Terminal Execution Engine | implemented | tested | bütün host komutları canlı doğrulanmadı |
| Dosya scope güvenliği | implemented (dirfd/`openat2`, hard link, `RESOLVE_NO_XDEV`) | tested | canlı Qwen senaryolarında proje dosya araçları kullanıldı |
| Süreç gözlemi | implemented | tested | yapılmadı |
| Uygulama keşfi | implemented | tested | yapılmadı |
| Paket/yapılandırma preview | implemented | tested | yapılmadı |
| Paket kurulumu / servis / kill / GUI açma | not_implemented | — | yapılmadı |
| Faz 10 genel | kod/test uygulandı | kabul, TOCTOU, hard link ve mount testleri | canlıda proje dosya araçları kullanıldı; tüm terminal/host komutları doğrulanmadı; `live_verified` değil |
