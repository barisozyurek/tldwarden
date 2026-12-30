use super::{RecordTexts, Texts};

pub static TEXTS: Texts = Texts {
    record: RecordTexts {
        domain: "Alan Adı",
        dates: "Tarihler",
        status: "Durum",
        registrar: "Kayıt Şirketi",
        name_servers: "Ad Sunucuları",
        dnssec: "DNSSEC",
        other: "Diğer",
        notices: "Bildirimler",

        registrant: "Alan Adı Sahibi",
        admin_contact: "İdari İrtibat",
        technical_contact: "Teknik İrtibat",
        billing_contact: "Fatura İrtibatı",
        abuse_contact: "Kötüye Kullanım İrtibatı",
        reseller: "Bayi",

        name: "Ad",
        ascii_name: "ASCII Adı",
        registry_id: "Kayıt Kimliği",
        state: "Kayıt Durumu",
        state_registered: "Kayıtlı",
        state_available: "Kayıtlı değil",
        state_unknown: "Bilinmiyor",
        transfer_lock: "Transfer Kilidi",
        locked: "Kilitli",
        not_locked: "Kilit yok",
        registered: "Kayıt Tarihi",
        updated: "Güncelleme Tarihi",
        expires: "Bitiş Tarihi",
        registrar_expires: "Bitiş Tarihi (Kayıt Şirketi)",
        from_registrar: "Kayıt Şirketi",
        registry_expires_per_registrar: "Otorite Bitişi (Kayıt Şirketi)",
        registrar_own_reply: "Kayıt Şirketi (kendi yanıtı)",
        transferred: "Transfer Tarihi",
        database_updated: "Veritabanı Güncellemesi",
        iana_id: "IANA Kimliği",
        url: "Web Adresi",
        whois_server: "WHOIS Sunucusu",
        abuse_email: "Kötüye Kullanım E-postası",
        abuse_phone: "Kötüye Kullanım Telefonu",
        name_server: "Ad Sunucusu",
        signed: "İmzalı",
        unsigned: "İmzasız",
        ds_record: "DS Kaydı",
        organization: "Kuruluş",
        address: "Adres",
        phone: "Telefon",
        fax: "Faks",
        email: "E-posta",
        id: "Kimlik",
        details: "Ayrıntı",
        notice: "Bildirim",

        statuses: [
            "Kısıtlama yok.",
            "Kısıtlama yok.",
            "Yönlendirilmemiş; ad çözümlenmiyor.",
            "Kayıt şirketi transferi engelliyor.",
            "Kayıt otoritesi transferi engelliyor.",
            "Kayıt şirketi silmeyi engelliyor.",
            "Kayıt otoritesi silmeyi engelliyor.",
            "Kayıt şirketi değişikliği engelliyor.",
            "Kayıt otoritesi değişikliği engelliyor.",
            "Kayıt şirketi yenilemeyi engelliyor.",
            "Kayıt otoritesi yenilemeyi engelliyor.",
            "Kayıt şirketi askıya almış; ad çözümlenmiyor.",
            "Kayıt otoritesi askıya almış; ad çözümlenmiyor.",
            "Silinmiş; ücret karşılığı hâlâ geri alınabilir.",
            "Yakında silinecek.",
            "Transfer sürüyor.",
            "Değişiklik sürüyor.",
            "Yenileme sürüyor.",
            "Yeni kaydedilmiş.",
            "Yakın zamanda otomatik yenilenmiş.",
            "Yakın zamanda yenilenmiş.",
            "Yakın zamanda transfer edilmiş.",
        ],
    },
    months: [
        "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim",
        "Kasım", "Aralık",
    ],
    months_short: [
        "Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara",
    ],

    empty_domain: "Bir alan adı girin.",
    invalid_domain: "Geçerli bir alan adı girin (örnek: ornek.com.tr).",
    subdomain: "Bu bir alt alan adı gibi görünüyor. Kayıtlı alan adını girin.",

    invalid_server_url: "Geçersiz sunucu adresi.",
    timeout: "Sunucu zamanında yanıt vermedi.",
    name_not_resolved: "Sunucu bulunamadı. İnternet bağlantınızı kontrol edin.",
    cannot_connect: "Sunucuya bağlanılamadı.",
    tls_failure: "Güvenli bağlantı kurulamadı (sertifika hatası).",
    response_too_large: "Sunucu yanıtı çok büyük.",
    unexpected_response: "Beklenmeyen yanıt.",
    unreadable_reply: "Sunucu yanıtı anlaşılamadı.",
    rate_limited: "Sorgu sınırı aşıldı. Daha sonra yeniden denenecek.",
    network_error: |code| format!("Ağ hatası (kod {code})."),
    rdap_status: |status| format!("RDAP sunucusu hata döndürdü (HTTP {status})."),
    bootstrap_failed: |e| format!("RDAP sunucu listesi alınamadı: {e}"),

    whois_timeout: "WHOIS sunucusu zamanında yanıt vermedi.",
    whois_oversize: "WHOIS yanıtı çok büyük veya çok yavaş.",
    whois_empty: "WHOIS sunucusu boş yanıt verdi.",
    whois_unreachable: |server| format!("WHOIS sunucusuna ulaşılamadı: {server}"),
    no_whois_server: |tld| format!(".{tld} uzantısı için WHOIS sunucusu bulunamadı."),
    no_rdap_server: |tld| format!(".{tld} uzantısı için listede RDAP sunucusu yok."),

    no_appdata: "APPDATA klasörü bulunamadı.",
    unexpected_folder: "Veriler silinmedi: beklenmeyen veri klasörü.",
    lock_failed: "Veri kilidi oluşturulamadı.",
    lock_busy: "Veri dosyası başka bir işlem tarafından kullanılıyor.",
    newer_version: "Veri dosyası daha yeni bir Tldwarden sürümüne ait. Uygulamayı güncelleyin.",
    read_failed: |e| format!("Veri dosyası okunamadı: {e}"),
    write_failed: |e| format!("Veri dosyası yazılamadı: {e}"),
    delete_failed: |e| format!("Veriler silinemedi: {e}"),
    corrupt_backed_up: |copy| format!("Veri dosyası bozuk. Bir kopyası saklandı: {copy}"),
    corrupt_not_backed_up: |e| format!("Veri dosyası bozuk ve yedeklenemedi: {e}"),
};

#[cfg(test)]
mod tests {
    use crate::{Locale, date};

    #[test]
    fn turkish_dates() {
        let noon = date::parse("2027-08-22").unwrap();
        assert_eq!(date::format_date_in(noon, Locale::Tr), "22 Ağustos 2027");
        let t = date::parse("2026-12-30T12:07:00Z").unwrap();
        let s = date::format_datetime_in(t, Locale::Tr);
        assert!(
            s.starts_with("30 Aralık 2026 ") && s.ends_with(":07"),
            "{s}"
        );
    }
}
