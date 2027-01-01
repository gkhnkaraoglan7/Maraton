MARATON – Nihai Ana Geliştirme Yol Haritası

Durum ayrımı: kodun yazılması, testlerin geçmesi ve canlı sistemde doğrulanması ayrı durumlardır. Mock veya birim testinin geçmesi `live_verified` sayılmaz. Tamamlanmamış bir yetenek tamamlanmış gösterilmez.

BÖLÜM 1 – Temel mimari ve altyapı
Faz	İçerik	Kod	Test	Canlı doğrulama	Durum
0	Sistem ve donanım envanteri	implemented	tested	envanter ölçüldü	accepted değil; `live_verified` kapanışı yok
1	Teknoloji araştırması ve proje gereksinimleri	implemented	izlenebilirlik kısmi	uygulanmadı	accepted değil
2	MARATON genel mimarisinin tasarımı	implemented	tested	üretim yolu Rust CLI	accepted değil; `live_verified` kapanışı yok
3	Rust proje iskeleti, modüler yapı ve temel sözleşmeler	implemented	tested	uygulanmadı	accepted değil
4	Policy Engine, Approval ve Tool Registry	implemented	tested	canlı deny denendi	accepted değil; `live_verified` kapanışı yok
4.1	Modelin araçları keşfetmesi ve araç kataloğu	implemented	tested	canlı katalog kullanıldı	accepted değil
5	Memory Engine: SQLite, FTS5, yedi hafıza kategorisi, sürümleme	implemented	tested	canlı görev belleği kullanıldı	accepted değil
5.5	Python altyapısının Rust'a taşınması	kısmi	tested	üretim `python -m maraton` Rust CLI çalıştırır	accepted değil; Python Policy/Memory/Gateway referans olarak duruyor
6	Qwen3.5-9B ModelClient, yerel API bağlantısı, streaming ve tool-call ayrıştırma	implemented	mock/birim testleri geçti	canlı bağlantı, streaming ve tool-call denendi	`live_verified` kapanışı yapılmadı

Faz 6 kabul kriteri: istemci yalnızca yerel `Qwen3.5-9B` `Q4_K_M` kullanır; cloud ve fallback reddedilir. Yerel Qwen3.5-9B ModelClient gerçek llama.cpp sunucusuna bağlandı; canlı bağlantı, streaming ve tool-call senaryoları denendi. Canlı test çalıştırılması fazın `live_verified` kapanışı değildir.

BÖLÜM 2 – MARATON'un merkezi beyni
Faz 7 – Autonomous Core & Agent Loop
Durum: kod ve testler tamamlandı; gerçek Qwen ile Agent Loop A–H senaryoları çalıştırıldı. Faz `live_verified` kapanışı yapılmadı.
Kod: tamamlandı. Test: mock/scripted `ModelClient` ile geçti. Canlı doğrulama: model kararları, tool-call geçmişi, tool-result geri dönüşü, hata sonrası alternatif deneme ve memory erişimi test edildi. `live_verified` değildir.

MARATON'un bütün sistemi yöneten merkezi karar mekanizması.
- Qwen'in merkezi akıl yürütme motoru olması.
- Doğal dilde hedef anlama.
- Hedefleri alt görevlere bölme.
- Bağımsız plan oluşturma.
- Araç seçimi ve araç çağrısı kararı.
- Araç sonuçlarını değerlendirme.
- Başarısız yöntemleri değiştirme.
- Görev tamamlanana kadar döngüyü sürdürme.
- Hafızadan önceki deneyimleri kullanma.
- Görev iptali, zaman aşımı ve kaynak yönetimi.
- Uzun görevlerin durumunu koruma.
Kabul kriteri: MARATON, örnek görevlerde sabit Python yönlendirmelerine bağımlı olmadan Qwen'in kararlarıyla plan oluşturabilmeli.
Ölçülebilir kod/test kabulü: `run_task` mock model ile plan, araç hazırlığı, iptal, tur/zaman sınırı ve `completion_claim` üretir. Faz 7 kapanışında gerçek yürütme kapalıydı. Faz 9 Executor `execution_enabled()` değerini açar. Canlı A–H senaryoları gerçek yerel Qwen3.5-9B ile çalıştırıldı. Canlı test çalıştırılması fazın `live_verified` kapanışı değildir.

Faz 8 – Independent Verification & Evidence Engine
Durum: kod ve testler depoda vardır. Faz `accepted` değildir. Faz 8 `live_verified` değildir.
Kod: Implemented. Test: Unit tested ve Integration tested. Python `src/maraton/verify` Rust Verification Engine istemcisidir; bağımsız Python motoru yoktur. Canlı doğrulama: bu GNOME/Wayland makinede File hash, Qwen + Command `uname`, Qwen + Browser `example.com`, salt okunur GUI crate canlı testleri ve Qwen CLI `--verify-window` koşuları kaydedildi. Live tested, Accepted değildir. Kod ve kapanış kriterleri `085cd389c17962c1203c842ce22720c780cea1fa` üzerinde donduruldu. Bağımsız tekrar paketi: [phase8-freeze/README.md](phase8-freeze/README.md). Ayrıntılı matris: [VERIFICATION.md](VERIFICATION.md).

Faz 8 bağımsız doğrulama çekirdeği sınırı:
- File Evidence Collector, Command Evidence Collector ve Browser Evidence Collector ayrı ayrı doğrulanır.
- GUI Evidence Collector canlı oturumdan pencere ve screenshot gözlemi toplar; kanıt yokken `Verified` üretmez.
- Mouse, klavye, ekran kontrolü ve Computer Use Faz 12 `phase_12_dependency` olarak kalır.
- Bu ayrım Faz 8 kabul kriterini düşürmez. Faz 8 kapanışı otomatik değildir.

MARATON'un yaptığı işi gerçekten kontrol edebilmesi.
- Independent Verification Engine.
- Evidence modeli.
- Evidence integrity ve SHA-256 hash kontrolü.
- File Evidence Collector.
- Browser, GUI ve Process Evidence arayüzleri.
- Verification Rules.
- Persistent Evidence Store.
- Audit entegrasyonu.
- Core Agent Loop entegrasyonu.
- Beklenen sonuç ve gerçek sonuç karşılaştırması.
- Dosya doğrulama ve SHA-256.
- Kod test sonuçlarının doğrulanması.
- Terminal işlemlerinin doğrulanması.
- GUI ve tarayıcı işlemlerinin doğrulanması.
- Ekran görüntüsü ve işlem kanıtı.
- Başarısız, belirsiz ve eksik sonuçların ayrılması.
- Kanıtsız başarı bildiriminin engellenmesi.
- Doğrulama geçmişinin tutulması.

Bu fazda canlı collector durumu:
- File Evidence Collector: geliştirme kapsamında dosya varlığı, okuma, boyut, SHA-256 ve path scope kontrolü.
- Process/Command: gerçek `terminal.run` yürütmesinden mühürlü makbuz ve Command Evidence üretilebilir; dış çağıranın verdiği komut çıktısı güvenilir kanıt sayılmaz; shell komutu çalıştırılmaz. Faz 8 kapanışı yoktur.
- Browser: gerçek Firefox/WebDriver sayfa gözleminden mühürlü makbuz ve Browser Evidence üretilebilir; navigation tek başına kanıt sayılmaz; model URL iddiası kanıt değildir. Faz 8 kapanışı yoktur.
- GUI: salt okunur gözlem collector'ı pencere durumu ve screenshot kanıtı üretir; mouse/klavye/ekran kontrolü yoktur. Capture helper'a açık descriptor veya anonim `memfd` ile verilir; helper portal kaynağını silmez. Anonim `memfd` capture Linux'ta `nlink == 0` olduğu için bu değer yalnızca gerçek `memfd` descriptor'ında kabul edilir; silinmiş regular file reddedilir. Capture helper sonrası mühürlenir; mühürsüz `memfd` okunmaz. Ayrı UID `maraton-gui-collector` daemon'ı ve oturum UID `maraton-gui-portal-broker` `systemd --user` servisi vardır. Üretim Core `config/maraton.toml` `[gui]` değerlerini kullanır. Collector veya broker yoksa `collect_gui` fail-closed reddeder; yerel helper fallback'i yoktur. Aynı-UID yerel depolama ve yerel helper yalnızca `test-support` altındadır. Kurulu ayrı UID collector'da host UID `/var/lib/maraton-gui-collector` dizinini okuyamaz. Canlı testler yerel helper yolunu, test sürecinin başlattığı broker + `memfd` yolunu ve kurulu systemd kullanıcı servisini ayrı çalıştırmıştır. Restart orphan tespiti vardır; otomatik silme yoktur. Faz 8 kapanışı bağımsız kabul ve kanıt aşamasına bırakılmıştır; `live_verified` işareti yoktur. Faz 12 başlatılmadı.
- GUI test ayrımı: birim/bütünleşme testleri GUI oturumu istemez. Canlı GUI testi varsayılan `cargo test` içinde `ignored` / `SKIPPED` kalır; GNOME/Wayland canlı doğrulaması `MARATON_GUI_LIVE=1`, `MARATON_GUI_COLLECTOR_SOCKET` ve collector grubu yenilenmiş oturum ile `cargo test -p maraton-verification --test gui_live --offline -- --ignored` çalıştırılarak yapılır. GUI oturumu yokken fail-closed ayrı `gui_no_session` komutuyla doğrulanır. Atlanmış canlı test başarılı canlı doğrulama sayılmaz. XFCE/X11 nested denemede Screenshot portalı olmadığı için gözlem fail-closed kaldı; bu XFCE desteği değildir.
- CLI doğrulama testleri geçici loopback port ve `MARATON_MODELS_CONFIG` kullanır. Üretim uç noktası `http://127.0.0.1:8080/v1` değişmez.

Kabul kriteri: Qwen bir işin tamamlandığını söylese bile MARATON bağımsız kanıt olmadan başarılı saymamalı.
Ölçülebilir kabul:
- `completion_claim` true olsa bile kanıt veya kural yoksa `verified_success` false kalır.
- Doğru dosya hash'i `Verified`, yanlış hash veya olmayan dosya `Failed` üretir.
- Kanıtsız görev `InsufficientEvidence`, desteklenmeyen canlı collector `NotImplemented`, collector/IO hatası `Error` üretir.
- Sahte kaynak, taklit collector kimliği, bozuk hash, path traversal, mükerrer ve çelişkili kanıt `Verified` üretmez.
- Model `verified_success` değerini doğrudan değiştiremez.
- GUI kontrolü Faz 12 `phase_12_dependency` olarak açıktır. GUI gözlem collector'ı Faz 8 doğrulamasıdır; Computer Use değildir.
- Terminal ve browser yürütmesi sonraki fazlarda açılmıştır; GUI gözlemi eklenmesi Faz 8 kapanışını otomatik yapmaz.
- Faz 12 GUI runtime, mouse, keyboard veya Computer Use bu görevde başlatılmaz.

Faz 9 – Real Tool Execution Engine
Durum: kod ve test kabulü tamamlandı. Gerçek Qwen ile araç yürütme ve sonuçların modele dönmesi canlı senaryolarda denendi. Faz `live_verified` kapanışı yapılmadı. Faz 8 hâlâ geliştirme aşamasındadır.
Kod: Rust Core → Gateway → Policy → Executor → Tool Result zinciri vardır. Test: güvenli test handler'ları ile birim/güvenlik testleri geçti. Canlı doğrulama: araç yürütme ve tool-result geri dönüşü denendi. `live_verified` değildir.

Mevcut karar veren Gateway'in gerçek araç çalıştırma altyapısına dönüştürülmesi.
- Tool Executor.
- Araç yaşam döngüsü.
- Parametre ve çıktı doğrulama.
- Timeout ve cancellation.
- Hata yönetimi.
- Idempotency.
- Kalıcı audit kayıtları.
- Araç sonuçlarının modele geri verilmesi.
- Risk bazlı izinler.
- Kritik işlemlerde onay.
- Araçların izole çalıştırılması.

Bu fazın kapsamı:
- Genel executor altyapısı ve yan etkisiz test araçları.
- Policy Engine tek güvenlik karar merkezi kalır.
- Model doğrudan executor çağıramaz.
- Shell, terminal, browser, GUI, keyfi dosya sistemi ve ağ adaptörleri bu fazda yoktur.

Kabul kriteri: Model bir araç çağrısı yaptığında Gateway bunu güvenli biçimde çalıştırabilmeli ve sonucu tekrar modele aktarabilmeli.
Ölçülebilir kod/test kabulü:
- Core → Gateway → Policy → Executor → Tool Result zinciri çalışır.
- Gerçek handler yalnızca kayıtlı, etkin ve izinli araçta çalışır.
- Input/output schema doğrulanır.
- Timeout ve cancellation ayrı durumlardır.
- Idempotency davranışı uygulanır.
- Handler çalışmadan önce SQLite üzerinde atomik idempotency rezervasyonu yapılır.
- Aynı anahtar için ikinci Gateway veya bağlantı handler çalıştıramaz.
- Belirsiz veya yarım kalmış rezervasyon otomatik retry üretmez.
- Kalıcı execution audit restart sonrasında okunur.
- Tool sonucu Agent Loop'a döner; `verified_success` üretmez.
- Canlı Qwen ile doğrulama ayrı durumdur.

BÖLÜM 3 – Bilgisayar ve internet kullanımı
Faz 10 – Terminal & Operating System Intelligence
Durum: kod ve test uygulandı. Canlı testte proje dosya araçları kullanıldı. Bu, bütün terminal/host komutlarının canlı doğrulandığını kanıtlamaz. Faz `live_verified` kapanışı yapılmadı. Faz 8 hâlâ geliştirme aşamasındadır. Faz 12 başlatılmadı.
Kod: yapılandırılmış `terminal.run` motoru, proje kapsamlı dosya araçları, süreç gözlemi, uygulama keşfi ve paket/yapılandırma önizlemesi Core → Gateway → Policy → Executor zincirine eklendi. Model serbest metni shell'e verilmez; `sh -c` / `bash -c` yoktur. Dosya scope dirfd/`openat2` üzerindedir; hard link okuması ve nested mount geçişi reddedilir. Test: kabul, TOCTOU, hard link ve mount testleri geçti. Canlı doğrulama: proje dosya araçları canlı Qwen senaryolarında kullanıldı. Terminal/host komutlarının tamamı canlı doğrulanmış değildir.
Bu fazda kapalı kalanlar: paket kurulum/kaldırma, sistem yapılandırması, sudo/root, servis değiştirme, süreç sonlandırma, GUI uygulama açma. Browser kontrolü Faz 11 kapsamındadır.

- Terminal komutları. Kod/test: yapılandırılmış executable + argv. Canlı: bütün host komutları doğrulanmadı.
- Dosya ve klasör yönetimi. Kod/test: proje kökü dirfd, `openat2`, symlink, hard link ve nested mount koruması. Canlı: proje dosya araçları Qwen senaryolarında kullanıldı. Yazma varsayılan kapalı; silme `destructive` ve kapalı.
- İşlem ve servis yönetimi. Kod/test: süreç gözlemi. Sonlandırma ve servis değişikliği kapalı.
- Sistem bilgisi edinme. Kod/test: allowlist gözlem komutları.
- Uygulama keşfi. Kod/test: PATH ve desktop entry. GUI açma Faz 12'dedir.
- Yazılım yükleme ve yapılandırma. Kod/test: inspect/preview. Gerçek kurulum kapalı.
- Ortam değişkenleri ve bağımlılık yönetimi. Kod/test: PATH kullanıcı değerine güvenilmez; bağımlılık inspect vardır.
- Sistem hatalarını araştırma ve çözme. Kod/test: yapılandırılmış hata kategorileri. Otomatik onarım yoktur.
Faz 11 – Browser Intelligence
Durum: kod ve test uygulandı. Gerçek Firefox + gerçek yerel Qwen ile canlı browser döngüsü çalıştırıldı. İlk deneme plan tekrarı nedeniyle başarısız oldu; ikinci deneme başarılı oldu. Faz `live_verified` kapanışı yapılmadı. Faz 8 hâlâ geliştirme aşamasındadır. Faz 12 başlatılmadı.
Kod: Firefox Snap için geckodriver/WebDriver runtime, izole profil ve genel `browser.*` araçları Core → Gateway → Policy → Executor zincirine eklendi. Qwen karar verir; siteye özel çözücü yoktur. Test: yerel HTTP sunucusu ve bu makinedeki gerçek Firefox ile geçti. Mock sonuç canlı Firefox sayılmaz. Canlı Qwen: G senaryosu test harness içinde `allow_browser_loopback_for_tests()` ile çalıştı. Üretim yolunda localhost engeli `localhost_blocked` olarak duruyor. Üretim localhost politikası gevşetilmedi. Test sunucusunun test sonunda SIGTERM ile kapatılması normal temizliktir.
Ayrıntı: [BROWSER_INTELLIGENCE.md](BROWSER_INTELLIGENCE.md).
- Firefox kontrolü. Kod/test: izole Snap profili, launch/close/restart. Canlı Qwen: gerçek Firefox ile denendi; `live_verified` değil.
- Sekme ve sayfa yönetimi. Kod/test: tabs, new/switch/close tab, navigate/back/forward/reload/wait.
- DOM ve erişilebilirlik ağacı okuma. Kod/test: DOM, görünür metin, yapısal ağaç; çıktı `untrusted`.
- Buton ve bağlantı tanıma. Kod/test: genel selector etkileşimi. Siteye özel buton kodu yoktur.
- Form doldurma. Kod/test: type/select/fill_form; fill göndermez.
- Dosya yükleme ve indirme. Kod/test: araçlar kayıtlıdır; varsayılan Policy deny. Handler default politikada çalışmaz.
- Web araştırması. Kod/test: genel gezinme ve okuma. Canlı Qwen yerel sayfa döngüsü denendi; genel web araştırması `live_verified` değildir.
- Sayfa içeriğini karşılaştırma. Qwen araç çıktısını karşılaştırır; ayrı karşılaştırma motoru yoktur.
- Dinamik sayfalarla çalışma. Kod/test: `browser.wait` selector/metin/URL koşulu, timeout ve iptal.
- Görsel ve yapısal tarayıcı kontrolü. Kod/test: screenshot dosyası ve hash. Verification kanıtı değildir.
Kabul: Browser sonucu `verified_success` üretmez. Verification ancak gerçek Browser Evidence ve bağımsız `BrowserSnapshot` kuralıyla `Verified` üretebilir.
Faz 12 – Computer Use & GUI Intelligence
Durum: henüz başlatılmadı.
- Ekran görüntüsü alma.
- Görsel arayüzü anlama.
- Fare ve klavye kontrolü.
- Pencere yönetimi.
- Uygulama açma ve kapatma.
- Menü ve diyaloglarla çalışma.
- Sürükleme ve bırakma.
- Çoklu uygulama arasında geçiş.
- Görsel işlem doğrulama.
- Daha önce tanımadığı uygulamaları keşfetme.
Bu üç fazın ortak hedefi: MARATON'un yalnızca özel API'lerle değil, gerçek bir bilgisayar kullanıcısı gibi uygulamalarla çalışabilmesi.
BÖLÜM 4 – Hafıza ve öğrenme zekâsı
Faz 13 – Advanced Memory Architecture
Durum: planlandı.
Letta'nın hafıza mimarisinin güçlü yönlerini MARATON'a kazandıracağız.
- Kısa süreli hafıza.
- Uzun süreli hafıza.
- Çalışma bağlamı.
- Kullanıcı hafızası.
- Makine hafızası.
- Proje hafızası.
- Görev hafızası.
- Deneyim hafızası.
- Skill ve tool hafızası.
- Önem ve güven puanlaması.
- Otomatik hafıza konsolidasyonu.
- Çelişkili bilgilerin yönetimi.
- Hafıza sürümleme.
- Git tabanlı hafıza geçmişi.
- Geri alma ve taşınabilir hafıza.
- Dreaming benzeri arka plan hafıza iyileştirmesi.
Kabul kriteri: MARATON önceki deneyimlerinden gerçekten yararlanmalı ve kullanıcı bilgisiyle makineye özel bilgileri birbirine karıştırmamalı.
Faz 14 – Skill Creator & Skill Intelligence
Durum: planlandı.
Hermes'in beceri oluşturma yaklaşımının MARATON'a kazandırılması.
- Eksik becerileri tespit etme.
- Yeni skill oluşturma.
- Skill talimatları yazma.
- Gerekli dosyaları oluşturma.
- Skill testleri hazırlama.
- Skill doğrulama.
- Başarılı skill'i etkinleştirme.
- Skill güncelleme.
- Skill versiyonlama.
- Başarısız skill'i geri alma.
- Skill performansını izleme.
- Kullanım geçmişinden beceri iyileştirme.
Kabul kriteri: MARATON bilmediği bir prosedürü öğrenip test ederek tekrar kullanılabilir bir beceriye dönüştürebilmeli.
Faz 15 – Tool Creator & Tool Intelligence
Durum: planlandı.
- Yeni araç tasarlama.
- Rust/Python araç kodu oluşturma.
- API adaptörleri geliştirme.
- Browser araçları geliştirme.
- GUI araçları geliştirme.
- Girdi ve çıktı şemaları oluşturma.
- Otomatik test üretme.
- İzole ortamda test.
- Güvenlik denetimi.
- Performans testi.
- Tool Registry'ye kontrollü kayıt.
- Araç sürümleme ve geri alma.
Kabul kriteri: MARATON yeni bir araç geliştirebilmeli, test edebilmeli ve başarılı olduğunda kullanıma alabilmeli.
Faz 16 – Research & Knowledge Acquisition
Durum: planlandı.
- İnternet araştırması.
- Dokümantasyon okuma.
- Yeni yazılım ve uygulamaları öğrenme.
- API öğrenme.
- Teknik problem araştırma.
- Bilgi kaynaklarını karşılaştırma.
- Bilginin güvenilirliğini değerlendirme.
- Yeni bilgi için test üretme.
- Doğrulanmış bilgileri hafızaya aktarma.
- Bilgi eksikliklerini tespit etme.
Kabul kriteri: Daha önce bilmediği bir teknolojiyi araştırıp öğrenerek yeni bir görevde kullanabilmeli.
Faz 17 – Experience Learning & Continuous Improvement
Durum: planlandı.
- Başarılı görevlerden öğrenme.
- Başarısız görevlerden öğrenme.
- Hataların nedenlerini analiz etme.
- Tekrarlanan hataları tespit etme.
- Daha iyi çözüm yöntemleri geliştirme.
- Deneyimleri hafızaya aktarma.
- Skill iyileştirme.
- Tool performansını değerlendirme.
- Öğrenilen yöntemleri yeni görevlere uygulama.
- Öğrenmenin gerçekten fayda sağlayıp sağlamadığını ölçme.
Kabul kriteri: Aynı görev tekrarlandığında önceki deneyim sayesinde daha başarılı veya verimli olmalı.
BÖLÜM 5 – Kendi kendini geliştiren sistem
Faz 18 – Self-Analysis Engine
Durum: planlandı.
MARATON'un kendisini analiz etmesi.
- Kendi mimarisini inceleme.
- Kaynak kodunu analiz etme.
- Eksik özellikleri belirleme.
- Hata ve performans sorunlarını tespit etme.
- Test kapsamını değerlendirme.
- Teknik borcu belirleme.
- Geliştirme önerileri üretme.
- Önceliklendirme.
Faz 19 – Self-Development & Code Improvement Engine
Durum: planlandı.
- Kendi kodunu iyileştirme.
- Yeni modüller geliştirme.
- Eksik özellikleri uygulama.
- Test üretme.
- Değişiklikleri izole ortamda çalıştırma.
- Regresyon testi.
- Performans karşılaştırması.
- Güvenlik denetimi.
- Değişiklikleri doğrulama.
- Sürümleme.
- Başarısız değişiklikleri geri alma.
Kabul kriteri: MARATON kendi kodunda bir iyileştirme yapabilmeli ve bu değişikliğin gerçekten işe yaradığını kanıtlayabilmeli.
BÖLÜM 6 – Sürekli çalışan dijital işçi
Faz 20 – Persistent Worker & Autonomous Task Management
Durum: planlandı.
- Sürekli görev takibi.
- Uzun süreli projeler.
- Arka plan görevleri.
- Zamanlanmış görevler.
- Tekrarlanan görevler.
- Görev önceliklendirme.
- Görev kuyruğu.
- Yeniden başlatma sonrası devam.
- Çökme sonrası kurtarma.
- Görev durumunun kalıcı kaydı.
- Kullanıcıya ilerleme raporu.
- Gerektiğinde kullanıcıdan karar isteme.
- Kendi gelişim hedeflerini takip etme.
MARATON yalnızca kullanıcı mesajı geldiğinde çalışan bir sistem olmayacak. Olaylara, zamanlamalara ve devam eden görevlere göre çalışabilecek.
Faz 21 – Multi-Agent & Delegation Intelligence
Durum: planlandı.
Agent Zero'nun alt ajan yaklaşımını daha kontrollü bir mimariyle geliştireceğiz.
- Alt görev oluşturma.
- Uzmanlaşmış yardımcı ajanlar.
- Araştırma ajanları.
- Kodlama ajanları.
- Test ajanları.
- Paralel görev yürütme.
- Alt ajan sonuçlarını karşılaştırma.
- Son kararın merkezi Core tarafından verilmesi.
- Ortak hafıza ve görev koordinasyonu.
- Kaynak ve süre yönetimi.
Önemli: Çok sayıda bağımsız ajan oluşturmak yerine, merkezi MARATON Core'un yönettiği kontrollü bir delegasyon sistemi olacak.
Faz 22 – Multimodal Intelligence
Durum: planlandı.
- Görsel anlama.
- Ekran görüntüsü analizi.
- Sesli komut.
- Sesli yanıt.
- Ses dosyası işleme.
- Görsel ve metinsel bilgileri birleştirme.
- Gerektiğinde farklı modellerden yararlanma.
- Model yeteneklerini görev ihtiyacına göre seçme.
Ana karar mekanizması yine MARATON Core olacak.
BÖLÜM 7 – Birleştirme, performans ve üstünlük
Faz 23 – Full System Integration
Durum: planlandı.
Bütün sistemleri tek bir mimaride birleştirme.
- Core.
- ModelClient.
- Memory Engine.
- Policy Engine.
- Tool Registry.
- Tool Gateway.
- Tool Executor.
- Verification Engine.
- Browser.
- GUI.
- Skill Creator.
- Tool Creator.
- Research Engine.
- Learning Engine.
- Self-Development Engine.
- Persistent Worker.
- Multi-Agent sistemi.
Bütün bileşenler aynı görev ve hafıza mimarisini kullanacak.
Faz 24 – Performance & Reliability Engineering
Durum: planlandı.
- CPU ve RAM optimizasyonu.
- GPU ve VRAM optimizasyonu.
- Model çıkarım performansı.
- Hafıza performansı.
- Paralel görev yönetimi.
- Kaynak sınırlandırması.
- Uzun süreli çalışma testleri.
- Çökme ve kurtarma testleri.
- Güvenlik testleri.
- Ölçeklenebilirlik.
- Hata toleransı.
Faz 25 – Comparative Benchmark & Superiority Validation
Durum: planlandı.
Agent Zero, Letta ve Hermes ile karşılaştırmalı testler.
- Aynı görevlerde başarı oranı.
- Firefox görevleri.
- GUI görevleri.
- Araştırma görevleri.
- Skill oluşturma.
- Tool oluşturma.
- Hafıza tutarlılığı.
- Uzun süreli görevler.
- Hatalardan öğrenme.
- Kendi kodunu geliştirme.
- Yeniden başlatma sonrası devam.
- Görev başına süre.
- Kaynak tüketimi.
- Güvenilirlik ve güvenlik.
Kabul kriteri: MARATON'un hangi alanlarda üstün, hangi alanlarda geride olduğunu gerçek ölçümlerle gösterebilmeliyiz. Test etmeden üstünlük iddiasında bulunmayacağız.

Nihai faz tablosu
Bölüm	Fazlar	Ana hedef	Durum
Temel altyapı	0–5.5	Core, Rust, hafıza, politika	tamamlandı
Temel altyapı	6	Yerel Qwen ModelClient	kod tamamlandı; canlı bağlantı denendi; `live_verified` kapanışı yok
Merkezi beyin	7	Planlama ve Agent Loop	kod/test tamam; A–H canlı senaryolar çalıştı; `live_verified` kapanışı yok
Merkezi beyin	8	Bağımsız doğrulama ve kanıt	kod/test depoda; File/Command/Browser/GUI collector vardır; bu makinede canlı koşular kaydedildi; accepted değil; `live_verified` kapanışı yok
Merkezi beyin	9	Gerçek araç yürütme	kod/test kabulü tamam; canlı Qwen araç dönüşü denendi; `live_verified` kapanışı yok
Bilgisayar kullanımı	10	Terminal ve işletim sistemi	kod/test uygulandı; canlıda proje dosya araçları kullanıldı; tüm host komutları doğrulanmadı
Bilgisayar kullanımı	11	Firefox Browser Intelligence	kod/test uygulandı; gerçek Firefox + Qwen denendi; üretim `localhost_blocked` duruyor; `live_verified` kapanışı yok
Bilgisayar kullanımı	12	GUI / Computer Use	planlandı; henüz başlatılmadı
Hafıza ve öğrenme	13–17	Gelişen hafıza, skill, tool, araştırma, deneyim	planlandı
Öz gelişim	18–19	Kendini analiz etme ve geliştirme	planlandı
Sürekli çalışma	20–22	Kalıcı görevler, alt ajanlar, multimodal	planlandı
Nihai sistem	23–25	Entegrasyon, optimizasyon, karşılaştırmalı test	planlandı

MARATON'un nihai mimari hedefi
Üç projenin özelliklerini bağımsız modüller olarak yan yana koymayacağız.
- Agent Zero'dan: Otonom görev yürütme, bilgisayar kullanımı, araçlar ve delegasyon.
- Letta'dan: Kalıcı, düzenlenebilir, gelişen ve konsolide edilen hafıza.
- Hermes'ten: Deneyimden öğrenme, skill oluşturma, araç ekosistemi ve sürekli çalışma.
Bunların üzerinde ise MARATON'a ait bağımsız bir Core bulunacak.

Bu Core:
- Ne yapılacağına karar verecek.
- Nasıl yapılacağını planlayacak.
- Gereken becerileri öğrenecek.
- Gereken araçları geliştirecek.
- Bilgisayarı kullanacak.
- Yaptığı işleri doğrulayacak.
- Deneyimlerini hafızaya kaydedecek.
- Kendi eksikliklerini tespit edecek.
- Kendini geliştirecek.
- Uzun süreli görevleri yönetecek.
Bundan sonraki çalışma kurallarımız
1. Her seferinde tek faz geliştireceğiz.
2. Cursor'a yalnızca o fazın kapsamını vereceğiz.
3. Cursor raporunu kaynak kodla karşılaştıracağız.
4. Kullanıcı GitHub'a push yaptıktan sonra commit'i inceleyeceğiz.
5. Eksik veya hatalı işleri tamamlamadan sonraki faza geçmeyeceğiz.
6. Her fazın testleri ve kabul kriterleri olacak.
7. Modelin yapabileceği işleri gereksiz Python kurallarıyla önceden sınırlamayacağız.
8. Rutin işlemlerde gereksiz onay istemeyeceğiz; kritik riskleri koruyacağız.
9. Kullanıcı hafızası ve makine hafızası taşınabilirlik açısından ayrılacak.
10. Tamamlanmamış bir yeteneği tamamlanmış göstermeyeceğiz.
