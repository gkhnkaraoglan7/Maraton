# MARATON Araç Sistemi

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bütün araçlar merkezi Tool Registry üzerinden yönetilir. Registry: `verified`.

## Kayıt alanları

| Alan | Durum |
| --- | --- |
| `tool_id` | verified |
| `name` | verified |
| `description` | verified |
| `input_schema` | verified |
| `output_schema` | verified |
| `permissions` | verified |
| `risk_level` | verified |
| `timeout_seconds` | implemented |
| `enabled` | verified |
| `verification_method` | implemented |
| `idempotency_behavior` | verified |

`idempotency_behavior` değerleri: `idempotent`, `conditional`, `non_idempotent`. Geçersiz değer kayıtta reddedilir.

## Seçim kuralları

- Model yalnızca Policy Engine süzgecinden geçen araçları görebilir. Durum: `verified`.
- Kayıtta olmayan araç çağrılamaz. Durum: `verified`.
- Yeni araç varsayılan olarak `enabled = false` kalır. Durum: `verified`.
- Test araçları açıkça etkinleştirilebilir. Durum: `verified`.
- Aynı `tool_id` ikinci kez kaydedilemez. Durum: `verified`.
- Dönen tanımlar kopyadır; model tanımı değiştiremez. Durum: `verified`.
- Model araç listesine sahte kayıt ekleyemez. Durum: `verified`.
- Yeni araç eklemek merkezi politikayı değiştirmez. Durum: `implemented`.

## Şema doğrulama

Desteklenen alt küme: `type`, `properties`, `required`, `additionalProperties`, `enum`, `minimum`, `maximum`, `minLength`, `maxLength`, `items`.

Desteklenmeyen anahtar kayıtta hata verir. Boolean, integer sayılmaz. Durum: `verified`.

## Çağrı hattı

Karar girişi `ToolGateway.prepare_call`dır. Yürütme girişi `ToolGateway.invoke_call`dır. Ham `execute` yolu kapalıdır. Rust `prepare_call`, `tool_id`, argümanlar, izinler, onay ve risk alanlarını `PrepareCall` isteği olarak alır.

1. `tool_id` Registry'de aranır.
2. Araç etkinliği kontrol edilir.
3. Argümanlar doğrulanır.
4. Policy Engine çağrılır.
5. Onay gerekiyorsa onay kontrol edilir.
6. Son karar oluşturulur.

`prepare_call` araç fonksiyonunu çağırmaz. `invoke_call` Policy allow sonrası Executor'ı çalıştırır. Ham `execute` çağrılırsa hata verir. Alternatif doğrudan çağrı yolu yoktur. Executor'a modelin ham JSON'u veya serbest metni verilmez.

Gateway, keşif listesine bakarak izin vermez. Her çağrıda Policy Engine kararını yeniden kontrol eder.

Sonuç alanları: `status`, `tool_id`, `decision`, `reason`, `validated_arguments`, `approval_id`, `execution_performed`.

Hat durumu: karar ve hazırlık `verified`. Rust yürütme: `implemented`, `tested`. Canlı Qwen araç yürütmesi ve tool-result dönüşü denendi; `live_verified` kapanışı yapılmadı.

Modelin ürettiği serbest metin komut olarak çalıştırılmaz. Durum: `verified`.

## Zaman aşımı ve idempotency

Tanım alanları kayıtta tutulur. Registry `timeout_seconds` Executor'da uygulanır. Timeout `timed_out`, iptal `cancelled` üretir. Idempotency anahtarı handler çalışmadan SQLite üzerinde rezerve edilir. `idempotent` ve `conditional` aynı doğrulanmış anahtarda başarılı sonucu tekrarlar, yarım veya belirsiz kaydı yeniden çalıştırmaz; `conditional` kayıt sözlüğündeki güvenli tekrar davranışıdır. `non_idempotent` belirsiz sonuçta otomatik tekrar yapmaz. Anahtar `task_id`, `tool_id` ve doğrulanmış argüman hash'inden oluşur. Durum: `implemented`, `tested`.

## Keşif

`list_enabled_for_model` yalnızca etkin kayıtları döndürür. Bu, model kataloğu değildir.

Model kataloğu `ToolGateway.list_tools_for_model` veya `discover_tools_for_model` ile üretilir. Süzgeç Policy Engine'dir:

- Registry'de yoksa gösterilmez.
- Devre dışıysa gösterilmez.
- Risk geçersizse gösterilmez.
- İzin eksikse gösterilmez.
- Policy Engine `deny` verirse gösterilmez.
- Kapalı risk sınıfları gösterilmez.

Modele sunulan alanlar: `tool_id`, `name`, `description`, `input_schema`.

**Keşif yürütme izni değildir.** Listelenen araç Gateway'de yeniden değerlendirilir. Listelenmeyen araç da Gateway'de reddedilir.

Durum: `verified`.

Core'un görev tavanına göre ek süzmesi: `not_implemented`.

## Bağdaştırıcılar

Faz 10 terminal ve OS araçları ile Faz 11 browser araçları Registry + Gateway + Policy + Executor zincirindedir. Durum: kod/test `implemented`. Canlı testte proje dosya araçları kullanıldı; bütün terminal/host komutları canlı doğrulanmadı. Gerçek Firefox + Qwen canlı denendi; üretim `localhost_blocked` duruyor. Faz 10 ve Faz 11 `live_verified` kapanışı yapılmadı.

Gözlem araçları açıkça etkinleştirilir: `terminal.run`, `terminal.discover`, `fs.list_directory`, `fs.read_file`, `fs.file_metadata`, `fs.search_files`, `process.*` gözlemleri, `app.*`, `package.inspect`, `dependency.inspect`, `package.preview`, `config.preview`.

Kapalı kalanlar: `fs.write_file`, `fs.create_directory`, `fs.move_file`, `fs.copy_file`, `fs.delete_file`, `process.kill`, `service.change`, `package.install`, `package.remove`, `config.apply`.

Browser araçları: `browser.status`, `browser.launch`, `browser.close`, `browser.restart`, `browser.tabs`, `browser.new_tab`, `browser.switch_tab`, `browser.close_tab`, `browser.navigate`, `browser.back`, `browser.forward`, `browser.reload`, `browser.wait`, `browser.get_page`, `browser.get_dom`, `browser.get_accessibility_tree`, `browser.get_visible_text`, `browser.get_page_metadata`, `browser.get_screenshot`, `browser.click`, `browser.type`, `browser.select`, `browser.scroll`, `browser.press_key`, `browser.hover`, `browser.fill_form`. Upload/download kayıtlıdır ve varsayılan kapalıdır. GUI bağdaştırıcısı yoktur. Durum: browser kod/test `implemented`; gerçek Firefox + Qwen canlı denendi; `live_verified` değil; GUI `not_implemented`; Faz 12 henüz başlatılmadı. Ayrıntı: [BROWSER_INTELLIGENCE.md](BROWSER_INTELLIGENCE.md).

`project_change` dosya araçları proje kökü dışına çıkamaz. Yazma önizlemesi `preview=true` ile diff üretir. Silme `destructive` ve varsayılan kapalıdır. Ayrıntı: [TERMINAL_OS.md](TERMINAL_OS.md).
