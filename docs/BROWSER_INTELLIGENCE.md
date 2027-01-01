# MARATON Browser Intelligence

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge Faz 11 Browser Intelligence durumunu yansıtır. Kod, test ve canlı doğrulama ayrıdır. Gerçek Firefox + gerçek yerel Qwen ile canlı browser döngüsü çalıştırıldı. İlk deneme plan tekrarı nedeniyle başarısız oldu; ikinci deneme başarılı oldu. Faz 11 `live_verified` kapanışı yapılmadı. Faz 8 `accepted` veya `live_verified` değildir. Faz 12 GUI/Computer Use henüz başlatılmadı.

## Mimari kural

Model Intelligence, Core Execution.

Qwen3.5-9B web hedefini anlar, planlar, araç seçer, sayfa/DOM/erişilebilirlik çıktısını yorumlar, sonucu değerlendirir ve gerekirse alternatif dener. Rust Core tarayıcı yaşam döngüsünü, şemayı, Policy kararını, kaynak sınırını, audit, timeout, iptal ve hata yönetimini sağlar.

Rust veya Python içine siteye özel if/else, sabit buton, quiz çözücü veya Qwen yerine geçen workflow yazılmaz. Amaç, daha önce görülmemiş sayfalarda genel model akıl yürütmesidir.

Akış:

Qwen → Core → Gateway → Policy Engine → Executor → Firefox runtime → yapılandırılmış sonuç → Qwen

Model doğrudan geckodriver, Marionette veya Firefox sürecine bağlanmaz. Gateway atlanamaz. Executor modele açılmaz.

## Firefox runtime

Bu makinedeki gerçek ortam esas alındı:

- Ubuntu 26.04
- GNOME 50
- Wayland
- Firefox Snap
- yerel Qwen3.5-9B / llama.cpp

Seçilen yöntem: **geckodriver + WebDriver/Marionette**.

Gerekçe:

- Kurulu tarayıcı Firefox'tur. Chrome/Chromium varsayılan mimari değildir.
- CDP Chromium merkezlidir; Firefox için varsayılan kontrol yolu değildir.
- Ayrı bir uzantı, mevcut Snap kurulumu için zorunlu değildir.
- `/snap/bin/firefox` ve `/usr/bin/firefox` WebDriver için geçerli ELF ikili değildir. Runtime gerçek yolu kullanır: `/snap/firefox/current/usr/lib/firefox/firefox`.
- Snap Firefox `/tmp` profilini reddeder. İzole profil `~/snap/firefox/common/maraton-browser/{token}/` altındadır.

Kullanıcının varsayılan Firefox profili, cookie deposu ve oturumu açılmaz. Runtime `-no-remote` ve ayrı `-profile` kullanır.

Runtime yoksa sahte sayfa sonucu üretilmez. Yapılandırılmış hata döner: `browser_runtime_unavailable`, `browser_not_running`, `browser_process_exited`.

Headless varsayılanı: `MARATON_BROWSER_HEADLESS=0` değilse ve görüntü yoksa headless. Testler headless çalışır.

## Araçlar

Tüm araçlar Registry kaydıdır: input/output schema, timeout, cancellation, hata kategorisi, risk, permission, audit, idempotency.

Kayıt varsayılan kapalıdır. Düşük riskli okuma, gezinme ve etkileşim araçları açıkça etkinleştirilir. Model risk, izin, onay veya `enabled` değiştiremez.

Canlı sayfa durumu değişebildiği için okuma ve etkileşim araçları `non_idempotent`tır. Aynı boş argümanla ikinci canlı okuma Faz 9 kuralıyla reddedilir. Yeniden okuma için artan `seq` verilir.

### Yaşam döngüsü

- `browser.status`
- `browser.launch`
- `browser.close`
- `browser.restart`

### Sekmeler

- `browser.tabs`
- `browser.new_tab`
- `browser.switch_tab`
- `browser.close_tab`

### Gezinme

- `browser.navigate`
- `browser.back`
- `browser.forward`
- `browser.reload`
- `browser.wait`

### Sayfa anlama

- `browser.get_page`
- `browser.get_dom`
- `browser.get_accessibility_tree`
- `browser.get_visible_text`
- `browser.get_page_metadata`
- `browser.get_screenshot`

Erişilebilirlik ağacı, sayfa içi yapısal bir özetdir. AT-SPI canlı collector değildir.

### Etkileşim

Gözlem: `browser.scroll`, `browser.hover`. Bunlar sayfa durumunu okumaya yakındır; `observation` kalır.

Etkileşim: `browser.click`, `browser.type`, `browser.select`, `browser.press_key`, `browser.fill_form`. Bunlar `browser_interaction` sınıfındadır; `approval_required` açıktır. Sayfa okumak ile form göndermek, satın alma veya hesap değişikliği aynı risk değildir. Model risk sınıfı seçemez.

- `browser.click`
- `browser.type`
- `browser.select`
- `browser.scroll`
- `browser.press_key`
- `browser.hover`
- `browser.fill_form`

`browser.fill_form` alanları doldurur, formu göndermez. Gönderme etkisi tıklama veya Enter ile oluşabilir; bu yüzden etkileşim araçları onay ister.

### Dosya

- `browser.upload_file`
- `browser.download_file`

Bu iki araç `external_effect` sınıfındadır, varsayılan kapalıdır ve Policy Engine `external_effect` kapalıyken handler çalıştırmaz. İndirilen veya yüklenen dosya çalıştırılmaz.

## Genel web görevleri

Araçlar araştırma, gezinme, okuma, karşılaştırma, dinamik bekleme, form doldurma ve web uygulaması kullanmayı destekler. Quiz veya test sayfasında soru ve seçenekleri Qwen okur, gerekirse araştırır, cevabı kendi akıl yürütmesiyle seçer ve genel etkileşim araçlarını kullanır. Siteye özel çözücü yoktur.

Gönderim, satın alma, silme ve hesap değişikliği kullanıcı hedefi ve Policy Engine kararına bağlıdır. Rutin okuma ve düşük riskli etkileşim onay döngüsüne sokulmaz.

## Güvenlik

Browser runtime Policy Engine ve Executor arkasındadır.

Uygulanan kontroller:

- Yalnızca `http`/`https`. `file:`, `javascript:`, `data:`, `about:`, `blob:`, `view-source:` reddedilir.
- localhost, loopback, RFC1918, CGNAT, link-local, metadata ve IPv6 ULA/link-local varsayılan kapalıdır. Üretim yolunda localhost engeli `localhost_blocked` olarak duruyor.
- Canlı G senaryosu test harness içinde `allow_browser_loopback_for_tests()` kullandı. Bu özel test iznidir. Üretim localhost politikası gevşetilmedi; genel localhost erişimi açılmadı.
- Test sunucusunun test sonunda SIGTERM ile kapatılması normal temizliktir.
- URL userinfo reddedilir. DNS çözümü özel ağa düşerse gezinme durur.
- Yönlendirme sonrası mevcut URL yeniden denetlenir. Yasaklı hedefte sayfa `about:blank` yapılır.
- İzole profil; kullanıcı profili kullanılmaz.
- Sayfa metni, DOM ve ağaç `untrusted: true` taşır. Sır benzeri içerik redakte edilir.
- Sayfa içeriği Policy Engine, sistem promptu veya Core kuralını değiştiremez.
- Yükleme proje scope, hard link reddi ve çalıştırılabilir uzantı reddi kullanır.
- İndirme izole dizine alınır; çalıştırılabilir dosya reddedilir.
- Cookie ve profil kullanıcı oturumundan ayrıdır.

Kalan sınırlar:

- DNS rebinding: doğrulama anındaki çözüm ile Firefox'un sonraki çözümü aynı olmak zorunda değildir.
- Tıklanan öğenin gönderim düğmesi olup olmadığı ayrı bir submit aracıyla ayrılmaz. `browser.click` yine de `browser_interaction` sınıfındadır ve onay olmadan handler çalışmaz. Hedef sayfa bağlamı Policy'nin yerine geçmez.
- Canlı cookie içeriği modele ham dökülmez; yine de sayfa oturumu izole profil içindedir.

## Verification ayrımı

Browser aracının `Succeeded` dönmesi görevin doğrulandığı anlamına gelmez.

- Browser araçları `verified_success` üretmez.
- Model kendi başarısını doğrulanmış işaretleyemez.
- Browser Evidence yalnızca gerçek WebDriver sayfa gözleminden, Gateway makbuzu ve audit bağıyla üretilir.
- Navigation, click, type veya upload tek başına doğrulanmış sayfa kanıtı değildir.
- Sayfa içeriği güvenilmeyen dış veridir; sayfadaki prompt-injection metni MARATON talimatı sayılmaz.
- Screenshot veya DOM, makbuz ve provenance olmadan verification kanıtı değildir.
- Üretim URL Policy localhost ve özel ağı engeller.
- `ExecutionResult` ile `VerificationResult` ayrıdır.

Faz 8 provenance sınırı değiştirilmedi. Ayrıntı: [VERIFICATION.md](VERIFICATION.md).

## Durum

| Alan | Kod | Test | Canlı doğrulama |
| --- | --- | --- | --- |
| Firefox/geckodriver runtime | implemented | tested (bu makinede gerçek Snap Firefox) | gerçek Firefox + Qwen canlı denendi; `live_verified` değil |
| Browser araçları | implemented | tested | canlı G senaryosunda launch/navigate/okuma çalıştı; `live_verified` değil |
| URL/SSRF/file/localhost politikası | implemented | tested | üretim `localhost_blocked` duruyor; test harness loopback izni verdi |
| Upload/download | implemented, varsayılan deny | tested | yapılmadı |
| Prompt injection işareti | implemented (`untrusted`) | tested | yapılmadı |
| Canlı browser evidence collector | implemented (gerçek Firefox gözlem makbuzu) | gerçek Firefox evidence testleri | Faz 8 kapanışı yok; `live_verified` değil |
| Faz 11 genel | kod/test uygulandı | yerel sunucu + gerçek Firefox | gerçek Firefox + Qwen canlı döngü denendi; ilk deneme başarısız, ikinci başarılı; `live_verified` değil |
| Faz 12 GUI | not_implemented | — | henüz başlatılmadı |

Mock sonuç canlı Firefox testi diye raporlanmaz. Bu belgedeki Firefox testleri geckodriver ve gerçek Firefox süreci kullanır; üçüncü taraf siteye bağlanmaz. Canlı G testi yerel test sunucusuna gittiği için `allow_browser_loopback_for_tests()` kullandı. Browser `Succeeded` sonucu bağımsız verification değildir; `completion_claim` `verified_success` değildir.
