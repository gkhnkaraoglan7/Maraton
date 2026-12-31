MARATON – Nihai Ana Geliştirme Yol Haritası
BÖLÜM 1 – Temel mimari ve altyapı
Faz	İçerik	Durum
0	Sistem ve donanım envanteri	✅
1	Teknoloji araştırması ve proje gereksinimleri	✅
2	MARATON genel mimarisinin tasarımı	✅
3	Rust proje iskeleti, modüler yapı ve temel sözleşmeler	✅
4	Policy Engine, Approval ve Tool Registry	✅
4.1	Modelin araçları keşfetmesi ve araç kataloğu	✅
5	Memory Engine: SQLite, FTS5, yedi hafıza kategorisi, sürümleme	✅
5.5	Python altyapısının Rust'a taşınması	✅
6	Qwen3.5-9B ModelClient, yerel API bağlantısı, streaming ve tool-call ayrıştırma	Kod tamamlandı; canlı doğrulama bekliyor
BÖLÜM 2 – MARATON'un merkezi beyni
Faz 7 – Autonomous Core & Agent Loop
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
Faz 8 – Independent Verification & Evidence Engine
MARATON'un yaptığı işi gerçekten kontrol edebilmesi.
- Bağımsız doğrulama motoru.
- Beklenen sonuç ve gerçek sonuç karşılaştırması.
- Dosya doğrulama ve SHA-256.
- Kod test sonuçlarının doğrulanması.
- Terminal işlemlerinin doğrulanması.
- GUI ve tarayıcı işlemlerinin doğrulanması.
- Ekran görüntüsü ve işlem kanıtı.
- Başarısız, belirsiz ve eksik sonuçların ayrılması.
- Kanıtsız başarı bildiriminin engellenmesi.
- Doğrulama geçmişinin tutulması.
Kabul kriteri: Qwen bir işin tamamlandığını söylese bile MARATON bağımsız kanıt olmadan başarılı saymamalı.
Faz 9 – Real Tool Execution Engine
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
Kabul kriteri: Model bir araç çağrısı yaptığında Gateway bunu güvenli biçimde çalıştırabilmeli ve sonucu tekrar modele aktarabilmeli.
BÖLÜM 3 – Bilgisayar ve internet kullanımı
Faz 10 – Terminal & Operating System Intelligence
- Terminal komutları.
- Dosya ve klasör yönetimi.
- İşlem ve servis yönetimi.
- Sistem bilgisi edinme.
- Uygulama keşfi.
- Yazılım yükleme ve yapılandırma.
- Ortam değişkenleri ve bağımlılık yönetimi.
- Sistem hatalarını araştırma ve çözme.
Faz 11 – Browser Intelligence
- Firefox kontrolü.
- Sekme ve sayfa yönetimi.
- DOM ve erişilebilirlik ağacı okuma.
- Buton ve bağlantı tanıma.
- Form doldurma.
- Dosya yükleme ve indirme.
- Web araştırması.
- Sayfa içeriğini karşılaştırma.
- Dinamik sayfalarla çalışma.
- Görsel ve yapısal tarayıcı kontrolü.
Faz 12 – Computer Use & GUI Intelligence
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
Bölüm	Fazlar	Ana hedef
Temel altyapı	0–6	Core, Rust, hafıza, politika, model
Merkezi beyin	7–9	Planlama, doğrulama, araç yürütme
Bilgisayar kullanımı	10–12	Terminal, Firefox, GUI
Hafıza ve öğrenme	13–17	Gelişen hafıza, skill, tool, araştırma, deneyim
Öz gelişim	18–19	Kendini analiz etme ve geliştirme
Sürekli çalışma	20–22	Kalıcı görevler, alt ajanlar, multimodal
Nihai sistem	23–25	Entegrasyon, optimizasyon, karşılaştırmalı test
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
