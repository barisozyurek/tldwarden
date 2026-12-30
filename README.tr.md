<p align="center">
  <img src="assets/tldwarden.svg" width="96" height="96" alt="Tldwarden simgesi: beyaz noktalı mavi kalkan">
</p>

<h1 align="center">Tldwarden</h1>

<p align="center">
  <a href="https://github.com/barisozyurek/tldwarden/releases/latest"><img src="https://img.shields.io/github/v/release/barisozyurek/tldwarden?label=s%C3%BCr%C3%BCm" alt="Son sürüm"></a>
  <a href="https://github.com/barisozyurek/tldwarden/stargazers"><img src="https://img.shields.io/github/stars/barisozyurek/tldwarden?style=flat&amp;label=y%C4%B1ld%C4%B1z" alt="GitHub yıldızları"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4" alt="Platform: Windows 10 ve 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/lisans-MIT-green" alt="Lisans: MIT"></a>
</p>

<p align="center"><a href="README.md">English</a> | Türkçe</p>

Alan adlarını takip eden hafif bir Windows uygulaması: ne zaman bitiyorlar, kayıtlı mı yoksa boştalar mı? Tam kayıtta transfer kilidi de görünür. Hem sahip olduğunuz hem de boşa çıkmasını beklediğiniz alan adları için kullanabilirsiniz.

<p align="center">
  <img src="assets/screenshot.tr.png" alt="Alan adlarını, tarihlerini ve kalan günleri listeleyen Tldwarden penceresi">
</p>

<p align="center">
  <img src="assets/screenshot-record.tr.png" width="49%" alt="Bir alan adının tam RDAP kaydı">
  <img src="assets/screenshot-settings.tr.png" width="49%" alt="Arka plan denetimi ve bitiş hatırlatması ayarları">
</p>

## Özellikler

- Kayıt, güncelleme ve bitiş tarihi, kalan gün, durum ve kayıt şirketi tek listede
- Arama, kayıt veya bitiş tarihine göre sıralama
- Düzenli veya ham görünümde tam WHOIS ve RDAP kaydı
- İsteğe bağlı arka plan denetimi (kapalı gelir); bitişe 90, 60, 30, 14, 7, 3 ve 1 gün kala ve son gün hatırlatma
- İsteğe bağlı Windows ile başlatma (kapalı gelir)
- Pencere kapanınca bildirim alanında çalışmaya devam eder (açık gelir, kapatılabilir)
- Türkçe ve İngilizce arayüz; sistem, açık veya koyu tema
- Yönetici izni olmadan kurulur, kaldırıldığında verilerinizi geride bırakmaz

## Gereksinimler

- Windows 10 veya 11, 64 bit
- [Windows App Runtime 2.x](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads), 2.6.4 veya üstü

## Kurulum

1. [Son sürümden](https://github.com/barisozyurek/tldwarden/releases/latest) `tldwarden-setup-<sürüm>.exe` dosyasını indirin.
2. Dosyayı açın ve **Kur**'u seçin. Yönetici izni gerekmez. Tldwarden'ı Başlat menüsünden açabilirsiniz; indirdiğiniz dosyayı silebilirsiniz.

Güncellemek için yeni kurulum dosyasını açın ve **Güncelle**'yi seçin; listeniz ve ayarlarınız korunur. Yeni bir sürüm çıktığında Ayarlar düğmesindeki noktadan ve Ayarlar > Hakkında bölümünden görebilirsiniz.

Dosya imzalı olmadığı ve henüz yeni olduğu için tarayıcınız ve Windows uyarı gösterebilir:

- Microsoft Edge: **Sil** düğmesinin yanındaki oka basıp **Yine de sakla**'yı seçin.
- Windows SmartScreen: **Ek bilgi**'yi, ardından **Yine de çalıştır**'ı seçin.

Dosyayı yalnızca bu deponun Releases sayfasından indirin. Her sürümde dosyanın SHA-256 değeri yazar; bunu PowerShell'deki `Get-FileHash` çıktısıyla karşılaştırabilirsiniz.

Kaldırmak için Windows Ayarları > Uygulamalar > Yüklü uygulamalar bölümünü kullanın. Bu işlem listenizi ve ayarlarınızı da siler.

## Gizlilik

Hesap, kullanım verisi toplama veya bize ait bir sunucu yok. Sorgular doğrudan alan adı kayıt kurumlarına (RDAP veya WHOIS), doğru kurumu bulmak için IANA'ya ve tam WHOIS kaydı için kayıt şirketine gider. WHOIS şifresiz bir protokoldür. En son sürüm GitHub'a, pencere açıldığında (son bir gün içinde yanıt alınmadıysa) ve Ayarlar > Hakkında bölümünü açtığınızda sorulur; alan adlarınız gönderilmez. Listeniz `%APPDATA%\Tldwarden` klasöründe kalır.

## Kayıt kurumlarının vermediği bilgiler

Her kurum her bilgiyi yayınlamaz. Örneğin `.de` ve `.eu` bitiş tarihi vermez, bu yüzden onlar için hatırlatma yapılamaz; `.im` transfer kilidini ve kayıt tarihini vermez. Eksik bilgiler bilinmiyor olarak gösterilir, tahmin edilmez.

## Adil kullanım

Tldwarden kendi listenizi takip etmeniz içindir; toplu sorgu yapmak veya kayıt verisi toplamak için kullanmayın. Kayıt kurumları sorgu sayısını sınırlar ve yaptığınız sorgular için onların kullanım koşulları geçerlidir. Çok fazla sorgu uyarısı alırsanız bir süre bekleyin veya denetleme sıklığını azaltın.

## Derleme

Yalnızca [Rust](https://rustup.rs) ve `x86_64-pc-windows-gnullvm` araç zinciri gerekir; Visual Studio gerekmez.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnullvm
cargo +stable-x86_64-pc-windows-gnullvm build --release
```

Oluşan `target\release\tldwarden.exe` kurulum dosyasının kendisidir; yayınlanan sürümde adı `tldwarden-setup-<sürüm>.exe` olur. Yalnızca Microsoft'un `windows-reactor` ve `windows-sys` paketleri kullanılır. Nasıl çalıştığı [docs/DESIGN.md](docs/DESIGN.md) belgesinde (İngilizce).

## Katkı

Hataları ve önerileri [Issues](https://github.com/barisozyurek/tldwarden/issues) bölümünden bildirebilirsiniz. Değişiklik göndermek için depoyu fork'layın, kendi kopyanızda bir dal açın ve `main` dalına pull request gönderin.

- Küçük bir düzeltmeden büyük değişiklikler için önce konu açın.
- Microsoft'un kendi paketleri dışında paket eklemeyin.
- Pull request göndermeden önce `cargo fmt`, `cargo clippy` ve `cargo test` çalıştırın.
- Kod, yorumlar ve belgeler İngilizcedir. Yeni dil eklemek için [Languages](docs/DESIGN.md#languages) bölümüne bakın.

## Lisans

[MIT](LICENSE). `.exe` içindeki bileşenlerin bildirimleri [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) dosyasında.
