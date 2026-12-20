//! 手で書いた小さなロケールデータ（en・ja）


// ---- 通貨 ----

pub struct Currency {
    pub code: &'static str,
    /// 小数の桁数
    pub digits: u8,
    pub us: &'static str,
    pub gb: &'static str,
    pub ja: &'static str,
    pub narrow: &'static str,
    pub en_one: &'static str,
    pub en_other: &'static str,
    pub ja_name: &'static str,
}

macro_rules! cur {
    ($c:expr, $d:expr, $us:expr, $gb:expr, $ja:expr, $n:expr, $one:expr, $other:expr, $jn:expr) => {
        Currency { code: $c, digits: $d, us: $us, gb: $gb, ja: $ja, narrow: $n, en_one: $one, en_other: $other, ja_name: $jn }
    };
}

pub static CURRENCIES: &[Currency] = &[
    cur!("USD", 2, "$", "US$", "$", "$", "US dollar", "US dollars", "米ドル"),
    cur!("EUR", 2, "€", "€", "€", "€", "euro", "euros", "ユーロ"),
    cur!("JPY", 0, "¥", "JP¥", "￥", "¥", "Japanese yen", "Japanese yen", "日本円"),
    cur!("GBP", 2, "£", "£", "£", "£", "British pound", "British pounds", "英国ポンド"),
    cur!("CNY", 2, "CN¥", "CN¥", "元", "¥", "Chinese yuan", "Chinese yuan", "中国人民元"),
    cur!("KRW", 0, "₩", "₩", "₩", "₩", "South Korean won", "South Korean won", "韓国ウォン"),
    cur!("INR", 2, "₹", "₹", "₹", "₹", "Indian rupee", "Indian rupees", "インド ルピー"),
    cur!("AUD", 2, "A$", "A$", "A$", "$", "Australian dollar", "Australian dollars", "オーストラリア ドル"),
    cur!("CAD", 2, "CA$", "CA$", "CA$", "$", "Canadian dollar", "Canadian dollars", "カナダ ドル"),
    cur!("CHF", 2, "CHF", "CHF", "CHF", "CHF", "Swiss franc", "Swiss francs", "スイス フラン"),
    cur!("HKD", 2, "HK$", "HK$", "HK$", "$", "Hong Kong dollar", "Hong Kong dollars", "香港ドル"),
    cur!("SGD", 2, "SGD", "SGD", "SGD", "$", "Singapore dollar", "Singapore dollars", "シンガポール ドル"),
    cur!("NZD", 2, "NZ$", "NZ$", "NZ$", "$", "New Zealand dollar", "New Zealand dollars", "ニュージーランド ドル"),
    cur!("MXN", 2, "MX$", "MX$", "MX$", "$", "Mexican peso", "Mexican pesos", "メキシコ ペソ"),
    cur!("BRL", 2, "R$", "R$", "R$", "R$", "Brazilian real", "Brazilian reals", "ブラジル レアル"),
    cur!("RUB", 2, "RUB", "RUB", "RUB", "₽", "Russian ruble", "Russian rubles", "ロシア ルーブル"),
    cur!("SEK", 2, "SEK", "SEK", "SEK", "kr", "Swedish krona", "Swedish kronor", "スウェーデン クローナ"),
    cur!("NOK", 2, "NOK", "NOK", "NOK", "kr", "Norwegian krone", "Norwegian kroner", "ノルウェー クローネ"),
    cur!("DKK", 2, "DKK", "DKK", "DKK", "kr", "Danish krone", "Danish kroner", "デンマーク クローネ"),
    cur!("PLN", 2, "PLN", "PLN", "PLN", "zł", "Polish zloty", "Polish zlotys", "ポーランド ズウォティ"),
    cur!("TRY", 2, "TRY", "TRY", "TRY", "₺", "Turkish lira", "Turkish Lira", "トルコ リラ"),
    cur!("ZAR", 2, "ZAR", "ZAR", "ZAR", "R", "South African rand", "South African rand", "南アフリカ ランド"),
    cur!("THB", 2, "THB", "THB", "THB", "฿", "Thai baht", "Thai baht", "タイ バーツ"),
    cur!("TWD", 2, "NT$", "NT$", "NT$", "$", "New Taiwan dollar", "New Taiwan dollars", "新台湾ドル"),
    cur!("IDR", 2, "IDR", "IDR", "IDR", "Rp", "Indonesian rupiah", "Indonesian rupiahs", "インドネシア ルピア"),
    cur!("MYR", 2, "MYR", "MYR", "MYR", "RM", "Malaysian ringgit", "Malaysian ringgits", "マレーシア リンギット"),
    cur!("PHP", 2, "PHP", "PHP", "PHP", "₱", "Philippine peso", "Philippine pesos", "フィリピン ペソ"),
    cur!("VND", 0, "₫", "₫", "₫", "₫", "Vietnamese dong", "Vietnamese dong", "ベトナム ドン"),
    cur!("ILS", 2, "₪", "₪", "₪", "₪", "Israeli new shekel", "Israeli new shekels", "イスラエル新シェケル"),
    cur!("AED", 2, "AED", "AED", "AED", "AED", "United Arab Emirates dirham", "UAE dirhams", "UAE ディルハム"),
    cur!("SAR", 2, "SAR", "SAR", "SAR", "SAR", "Saudi riyal", "Saudi riyals", "サウジアラビア リヤル"),
    cur!("CZK", 2, "CZK", "CZK", "CZK", "Kč", "Czech koruna", "Czech korunas", "チェコ コルナ"),
    cur!("HUF", 2, "HUF", "HUF", "HUF", "Ft", "Hungarian forint", "Hungarian forints", "ハンガリー フォリント"),
    cur!("ARS", 2, "ARS", "ARS", "ARS", "$", "Argentine peso", "Argentine pesos", "アルゼンチン ペソ"),
    cur!("CLP", 0, "CLP", "CLP", "CLP", "$", "Chilean peso", "Chilean pesos", "チリ ペソ"),
    cur!("COP", 2, "COP", "COP", "COP", "$", "Colombian peso", "Colombian pesos", "コロンビア ペソ"),
    cur!("EGP", 2, "EGP", "EGP", "EGP", "E£", "Egyptian pound", "Egyptian pounds", "エジプト ポンド"),
    cur!("NGN", 2, "NGN", "NGN", "NGN", "₦", "Nigerian naira", "Nigerian nairas", "ナイジェリア ナイラ"),
    cur!("BHD", 3, "BHD", "BHD", "BHD", "BHD", "Bahraini dinar", "Bahraini dinars", "バーレーン ディナール"),
    cur!("KWD", 3, "KWD", "KWD", "KWD", "KWD", "Kuwaiti dinar", "Kuwaiti dinars", "クウェート ディナール"),
    cur!("ISK", 0, "ISK", "ISK", "ISK", "kr", "Icelandic króna", "Icelandic krónur", "アイスランド クローナ"),
];

pub fn currency(code: &str) -> Option<&'static Currency> {
    CURRENCIES.iter().find(|c| c.code == code)
}

/// 通貨の小数の桁数（知らない通貨は 2）
pub fn currency_digits(code: &str) -> u8 {
    currency(code).map_or(2, |c| c.digits)
}

// ---- 単位 ----

pub struct Unit {
    pub id: &'static str,
    /// 英語: short（単数・複数）・narrow・long（単数・複数）。{0} が数
    pub en: [&'static str; 5],
    /// 日本語: short・narrow・long
    pub ja: [&'static str; 3],
}

macro_rules! unit {
    ($id:expr, [$a:expr, $b:expr, $c:expr, $d:expr, $e:expr], [$f:expr, $g:expr, $h:expr]) => {
        Unit { id: $id, en: [$a, $b, $c, $d, $e], ja: [$f, $g, $h] }
    };
}

pub static UNITS: &[Unit] = &[
    unit!("acre", ["{0} ac", "{0} ac", "{0}ac", "{0} acre", "{0} acres"], ["{0} ac", "{0}ac", "{0} エーカー"]),
    unit!("bit", ["{0} bit", "{0} bit", "{0}bit", "{0} bit", "{0} bits"], ["{0} bit", "{0}bit", "{0} ビット"]),
    unit!("byte", ["{0} byte", "{0} byte", "{0}B", "{0} byte", "{0} bytes"], ["{0} byte", "{0}B", "{0} バイト"]),
    unit!("celsius", ["{0}°C", "{0}°C", "{0}°C", "{0} degree Celsius", "{0} degrees Celsius"], ["{0}°C", "{0}°C", "摂氏 {0} 度"]),
    unit!("centimeter", ["{0} cm", "{0} cm", "{0}cm", "{0} centimeter", "{0} centimeters"], ["{0} cm", "{0}cm", "{0} センチメートル"]),
    unit!("day", ["{0} day", "{0} days", "{0}d", "{0} day", "{0} days"], ["{0} 日", "{0}日", "{0} 日"]),
    unit!("degree", ["{0} deg", "{0} deg", "{0}°", "{0} degree", "{0} degrees"], ["{0} 度", "{0}°", "{0} 度"]),
    unit!("fahrenheit", ["{0}°F", "{0}°F", "{0}°", "{0} degree Fahrenheit", "{0} degrees Fahrenheit"], ["{0}°F", "{0}°", "華氏 {0} 度"]),
    unit!("fluid-ounce", ["{0} fl oz", "{0} fl oz", "{0}fl oz", "{0} fluid ounce", "{0} fluid ounces"], ["{0} fl oz", "{0}fl oz", "{0} 液量オンス"]),
    unit!("foot", ["{0} ft", "{0} ft", "{0}′", "{0} foot", "{0} feet"], ["{0} ft", "{0}′", "{0} フィート"]),
    unit!("gallon", ["{0} gal", "{0} gal", "{0}gal", "{0} gallon", "{0} gallons"], ["{0} gal", "{0}gal", "{0} ガロン"]),
    unit!("gigabit", ["{0} Gb", "{0} Gb", "{0}Gb", "{0} gigabit", "{0} gigabits"], ["{0} Gb", "{0}Gb", "{0} ギガビット"]),
    unit!("gigabyte", ["{0} GB", "{0} GB", "{0}GB", "{0} gigabyte", "{0} gigabytes"], ["{0} GB", "{0}GB", "{0} ギガバイト"]),
    unit!("gram", ["{0} g", "{0} g", "{0}g", "{0} gram", "{0} grams"], ["{0} g", "{0}g", "{0} グラム"]),
    unit!("hectare", ["{0} ha", "{0} ha", "{0}ha", "{0} hectare", "{0} hectares"], ["{0} ha", "{0}ha", "{0} ヘクタール"]),
    unit!("hour", ["{0} hr", "{0} hr", "{0}h", "{0} hour", "{0} hours"], ["{0} 時間", "{0}時間", "{0} 時間"]),
    unit!("inch", ["{0} in", "{0} in", "{0}″", "{0} inch", "{0} inches"], ["{0} in", "{0}″", "{0} インチ"]),
    unit!("kilobit", ["{0} kb", "{0} kb", "{0}kb", "{0} kilobit", "{0} kilobits"], ["{0} kb", "{0}kb", "{0} キロビット"]),
    unit!("kilobyte", ["{0} kB", "{0} kB", "{0}kB", "{0} kilobyte", "{0} kilobytes"], ["{0} kB", "{0}kB", "{0} キロバイト"]),
    unit!("kilogram", ["{0} kg", "{0} kg", "{0}kg", "{0} kilogram", "{0} kilograms"], ["{0} kg", "{0}kg", "{0} キログラム"]),
    unit!("kilometer", ["{0} km", "{0} km", "{0}km", "{0} kilometer", "{0} kilometers"], ["{0} km", "{0}km", "{0} キロメートル"]),
    unit!("liter", ["{0} L", "{0} L", "{0}L", "{0} liter", "{0} liters"], ["{0} L", "{0}L", "{0} リットル"]),
    unit!("megabit", ["{0} Mb", "{0} Mb", "{0}Mb", "{0} megabit", "{0} megabits"], ["{0} Mb", "{0}Mb", "{0} メガビット"]),
    unit!("megabyte", ["{0} MB", "{0} MB", "{0}MB", "{0} megabyte", "{0} megabytes"], ["{0} MB", "{0}MB", "{0} メガバイト"]),
    unit!("meter", ["{0} m", "{0} m", "{0}m", "{0} meter", "{0} meters"], ["{0} m", "{0}m", "{0} メートル"]),
    unit!("microsecond", ["{0} μs", "{0} μs", "{0}μs", "{0} microsecond", "{0} microseconds"], ["{0} μs", "{0}μs", "{0} マイクロ秒"]),
    unit!("mile", ["{0} mi", "{0} mi", "{0}mi", "{0} mile", "{0} miles"], ["{0} mi", "{0}mi", "{0} マイル"]),
    unit!("mile-scandinavian", ["{0} smi", "{0} smi", "{0}smi", "{0} mile-scandinavian", "{0} miles-scandinavian"], ["{0} smi", "{0}smi", "{0} スカンジナビア マイル"]),
    unit!("milliliter", ["{0} mL", "{0} mL", "{0}mL", "{0} milliliter", "{0} milliliters"], ["{0} mL", "{0}mL", "{0} ミリリットル"]),
    unit!("millimeter", ["{0} mm", "{0} mm", "{0}mm", "{0} millimeter", "{0} millimeters"], ["{0} mm", "{0}mm", "{0} ミリメートル"]),
    unit!("millisecond", ["{0} ms", "{0} ms", "{0}ms", "{0} millisecond", "{0} milliseconds"], ["{0} ms", "{0}ms", "{0} ミリ秒"]),
    unit!("minute", ["{0} min", "{0} min", "{0}m", "{0} minute", "{0} minutes"], ["{0} 分", "{0}分", "{0} 分"]),
    unit!("month", ["{0} mth", "{0} mths", "{0}m", "{0} month", "{0} months"], ["{0} か月", "{0}か月", "{0} か月"]),
    unit!("nanosecond", ["{0} ns", "{0} ns", "{0}ns", "{0} nanosecond", "{0} nanoseconds"], ["{0} ns", "{0}ns", "{0} ナノ秒"]),
    unit!("ounce", ["{0} oz", "{0} oz", "{0}oz", "{0} ounce", "{0} ounces"], ["{0} oz", "{0}oz", "{0} オンス"]),
    unit!("percent", ["{0}%", "{0}%", "{0}%", "{0} percent", "{0} percent"], ["{0}%", "{0}%", "{0} パーセント"]),
    unit!("petabyte", ["{0} PB", "{0} PB", "{0}PB", "{0} petabyte", "{0} petabytes"], ["{0} PB", "{0}PB", "{0} ペタバイト"]),
    unit!("pound", ["{0} lb", "{0} lb", "{0}#", "{0} pound", "{0} pounds"], ["{0} lb", "{0}lb", "{0} ポンド"]),
    unit!("second", ["{0} sec", "{0} sec", "{0}s", "{0} second", "{0} seconds"], ["{0} 秒", "{0}秒", "{0} 秒"]),
    unit!("stone", ["{0} st", "{0} st", "{0}st", "{0} stone", "{0} stone"], ["{0} st", "{0}st", "{0} ストーン"]),
    unit!("terabit", ["{0} Tb", "{0} Tb", "{0}Tb", "{0} terabit", "{0} terabits"], ["{0} Tb", "{0}Tb", "{0} テラビット"]),
    unit!("terabyte", ["{0} TB", "{0} TB", "{0}TB", "{0} terabyte", "{0} terabytes"], ["{0} TB", "{0}TB", "{0} テラバイト"]),
    unit!("week", ["{0} wk", "{0} wks", "{0}w", "{0} week", "{0} weeks"], ["{0} 週間", "{0}週間", "{0} 週間"]),
    unit!("yard", ["{0} yd", "{0} yd", "{0}yd", "{0} yard", "{0} yards"], ["{0} yd", "{0}yd", "{0} ヤード"]),
    unit!("year", ["{0} yr", "{0} yrs", "{0}y", "{0} year", "{0} years"], ["{0} 年", "{0}年", "{0} 年"]),
];

pub fn unit(id: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| u.id == id)
}

/// 単位どうしの「毎」の決まった形: (分子, 分母, en short, en narrow, en long 単数, en long 複数, ja short, ja narrow, ja long)
pub static PER_UNITS: &[(&str, &str, [&str; 4], [&str; 3])] = &[
    ("kilometer", "hour", ["{0} km/h", "{0}km/h", "{0} kilometer per hour", "{0} kilometers per hour"], ["{0} km/h", "{0}km/h", "時速 {0} キロメートル"]),
    ("mile", "hour", ["{0} mph", "{0}mph", "{0} mile per hour", "{0} miles per hour"], ["{0} mph", "{0}mph", "時速 {0} マイル"]),
    ("meter", "second", ["{0} m/s", "{0}m/s", "{0} meter per second", "{0} meters per second"], ["{0} m/s", "{0}m/s", "毎秒 {0} メートル"]),
];

/// 分母にしたときの短い名前
pub fn per_short(den: &str) -> &'static str {
    match den {
        "hour" => "h",
        "minute" => "min",
        "second" => "s",
        "day" => "d",
        "week" => "w",
        "month" => "m",
        "year" => "y",
        _ => "",
    }
}

// ---- 地域・言語・文字・暦の名前 ----

/// (コード, en, ja)
pub static REGIONS: &[(&str, &str, &str)] = &[
    ("US", "United States", "アメリカ合衆国"),
    ("JP", "Japan", "日本"),
    ("GB", "United Kingdom", "イギリス"),
    ("CN", "China", "中国"),
    ("KR", "South Korea", "韓国"),
    ("KP", "North Korea", "北朝鮮"),
    ("TW", "Taiwan", "台湾"),
    ("HK", "Hong Kong SAR China", "中華人民共和国香港特別行政区"),
    ("DE", "Germany", "ドイツ"),
    ("FR", "France", "フランス"),
    ("IT", "Italy", "イタリア"),
    ("ES", "Spain", "スペイン"),
    ("PT", "Portugal", "ポルトガル"),
    ("NL", "Netherlands", "オランダ"),
    ("BE", "Belgium", "ベルギー"),
    ("CH", "Switzerland", "スイス"),
    ("AT", "Austria", "オーストリア"),
    ("SE", "Sweden", "スウェーデン"),
    ("NO", "Norway", "ノルウェー"),
    ("DK", "Denmark", "デンマーク"),
    ("FI", "Finland", "フィンランド"),
    ("IE", "Ireland", "アイルランド"),
    ("PL", "Poland", "ポーランド"),
    ("RU", "Russia", "ロシア"),
    ("UA", "Ukraine", "ウクライナ"),
    ("TR", "Türkiye", "トルコ"),
    ("GR", "Greece", "ギリシャ"),
    ("CA", "Canada", "カナダ"),
    ("MX", "Mexico", "メキシコ"),
    ("BR", "Brazil", "ブラジル"),
    ("AR", "Argentina", "アルゼンチン"),
    ("CL", "Chile", "チリ"),
    ("CO", "Colombia", "コロンビア"),
    ("PE", "Peru", "ペルー"),
    ("AU", "Australia", "オーストラリア"),
    ("NZ", "New Zealand", "ニュージーランド"),
    ("IN", "India", "インド"),
    ("PK", "Pakistan", "パキスタン"),
    ("BD", "Bangladesh", "バングラデシュ"),
    ("ID", "Indonesia", "インドネシア"),
    ("MY", "Malaysia", "マレーシア"),
    ("SG", "Singapore", "シンガポール"),
    ("TH", "Thailand", "タイ"),
    ("VN", "Vietnam", "ベトナム"),
    ("PH", "Philippines", "フィリピン"),
    ("SA", "Saudi Arabia", "サウジアラビア"),
    ("AE", "United Arab Emirates", "アラブ首長国連邦"),
    ("IL", "Israel", "イスラエル"),
    ("EG", "Egypt", "エジプト"),
    ("ZA", "South Africa", "南アフリカ"),
    ("NG", "Nigeria", "ナイジェリア"),
    ("KE", "Kenya", "ケニア"),
    ("CZ", "Czechia", "チェコ"),
    ("HU", "Hungary", "ハンガリー"),
    ("RO", "Romania", "ルーマニア"),
    ("IS", "Iceland", "アイスランド"),
    ("001", "world", "世界"),
    ("419", "Latin America", "ラテンアメリカ"),
    ("150", "Europe", "ヨーロッパ"),
    ("UN", "United Nations", "国際連合"),
    ("EU", "European Union", "欧州連合"),
];

/// (コード, en, ja)
pub static LANGUAGES: &[(&str, &str, &str)] = &[
    ("en", "English", "英語"),
    ("ja", "Japanese", "日本語"),
    ("zh", "Chinese", "中国語"),
    ("ko", "Korean", "韓国語"),
    ("fr", "French", "フランス語"),
    ("de", "German", "ドイツ語"),
    ("es", "Spanish", "スペイン語"),
    ("it", "Italian", "イタリア語"),
    ("pt", "Portuguese", "ポルトガル語"),
    ("ru", "Russian", "ロシア語"),
    ("ar", "Arabic", "アラビア語"),
    ("hi", "Hindi", "ヒンディー語"),
    ("th", "Thai", "タイ語"),
    ("vi", "Vietnamese", "ベトナム語"),
    ("id", "Indonesian", "インドネシア語"),
    ("tr", "Turkish", "トルコ語"),
    ("nl", "Dutch", "オランダ語"),
    ("pl", "Polish", "ポーランド語"),
    ("sv", "Swedish", "スウェーデン語"),
    ("da", "Danish", "デンマーク語"),
    ("fi", "Finnish", "フィンランド語"),
    ("nb", "Norwegian Bokmål", "ノルウェー語（ブークモール）"),
    ("no", "Norwegian", "ノルウェー語"),
    ("el", "Greek", "ギリシャ語"),
    ("he", "Hebrew", "ヘブライ語"),
    ("uk", "Ukrainian", "ウクライナ語"),
    ("cs", "Czech", "チェコ語"),
    ("hu", "Hungarian", "ハンガリー語"),
    ("ro", "Romanian", "ルーマニア語"),
    ("bn", "Bangla", "ベンガル語"),
    ("fa", "Persian", "ペルシア語"),
    ("ms", "Malay", "マレー語"),
    ("la", "Latin", "ラテン語"),
    ("und", "Unknown language", "言語不明"),
];

/// 方言として特別な名前を持つもの: (タグ, en, ja)
pub static DIALECTS: &[(&str, &str, &str)] = &[
    ("en-US", "American English", "アメリカ英語"),
    ("en-GB", "British English", "イギリス英語"),
    ("en-AU", "Australian English", "オーストラリア英語"),
    ("en-CA", "Canadian English", "カナダ英語"),
    ("fr-CA", "Canadian French", "カナダのフランス語"),
    ("fr-CH", "Swiss French", "スイスのフランス語"),
    ("es-419", "Latin American Spanish", "ラテンアメリカのスペイン語"),
    ("es-ES", "European Spanish", "ヨーロッパのスペイン語"),
    ("es-MX", "Mexican Spanish", "メキシコのスペイン語"),
    ("pt-BR", "Brazilian Portuguese", "ブラジルのポルトガル語"),
    ("pt-PT", "European Portuguese", "ヨーロッパのポルトガル語"),
    ("zh-Hans", "Simplified Chinese", "簡体中国語"),
    ("zh-Hant", "Traditional Chinese", "繁体中国語"),
];

/// (コード, en, ja)
pub static SCRIPTS: &[(&str, &str, &str)] = &[
    ("Latn", "Latin", "ラテン文字"),
    ("Cyrl", "Cyrillic", "キリル文字"),
    ("Arab", "Arabic", "アラビア文字"),
    ("Hans", "Simplified Han", "簡体字中国語"),
    ("Hant", "Traditional Han", "繁体字中国語"),
    ("Jpan", "Japanese", "日本語の文字"),
    ("Kore", "Korean", "韓国語の文字"),
    ("Hira", "Hiragana", "ひらがな"),
    ("Kana", "Katakana", "カタカナ"),
    ("Hani", "Han", "漢字"),
    ("Grek", "Greek", "ギリシア文字"),
    ("Hebr", "Hebrew", "ヘブライ文字"),
    ("Deva", "Devanagari", "デーバナーガリー文字"),
    ("Thai", "Thai", "タイ文字"),
];

/// (コード, en, ja)
pub static CALENDARS: &[(&str, &str, &str)] = &[
    ("gregory", "Gregorian Calendar", "西暦（グレゴリオ暦）"),
    ("iso8601", "ISO-8601 Calendar", "ISO-8601 暦"),
    ("japanese", "Japanese Calendar", "和暦"),
    ("buddhist", "Buddhist Calendar", "仏暦"),
    ("chinese", "Chinese Calendar", "中国暦"),
    ("islamic", "Islamic Calendar", "イスラム暦"),
    ("hebrew", "Hebrew Calendar", "ヘブライ暦"),
    ("persian", "Persian Calendar", "ペルシア暦"),
    ("roc", "Minguo Calendar", "中華民国暦"),
];

/// DisplayNames の dateTimeField: (名前, en long, en short, en narrow, ja)
pub static FIELDS: &[(&str, &str, &str, &str, &str)] = &[
    ("era", "era", "era", "era", "時代"),
    ("year", "year", "yr.", "yr", "年"),
    ("quarter", "quarter", "qtr.", "qtr", "四半期"),
    ("month", "month", "mo.", "mo", "月"),
    ("weekOfYear", "week", "wk.", "wk", "週"),
    ("weekday", "day of the week", "day of the week", "day of the week", "曜日"),
    ("day", "day", "day", "day", "日"),
    ("dayPeriod", "AM/PM", "AM/PM", "AM/PM", "午前/午後"),
    ("hour", "hour", "hr.", "hr", "時"),
    ("minute", "minute", "min.", "min", "分"),
    ("second", "second", "sec.", "sec", "秒"),
    ("timeZoneName", "time zone", "zone", "zone", "タイムゾーン"),
];

// ---- 月・曜日 ----

pub static EN_MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
pub static EN_MONTHS_SHORT: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub static EN_DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub static EN_DAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub static EN_DAYS_NARROW: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];
pub static JA_DAYS: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];

// ---- タイムゾーンの名前 ----

pub struct ZoneName {
    /// この名前を使う IANA の識別子
    pub zones: &'static [&'static str],
    /// en-US の短い名前（標準・夏）。なければ GMT+N
    pub us_short: Option<(&'static str, &'static str)>,
    /// en-GB の短い名前
    pub gb_short: Option<(&'static str, &'static str)>,
    /// ja の短い名前
    pub ja_short: Option<(&'static str, &'static str)>,
    pub en_long: (&'static str, &'static str),
    pub ja_long: (&'static str, &'static str),
    /// 総称の名前（long・short）
    pub en_generic: (&'static str, &'static str),
}

macro_rules! zn {
    ([$($z:expr),*], $us:expr, $gb:expr, $jas:expr, $el:expr, $jl:expr, $gen:expr) => {
        ZoneName { zones: &[$($z),*], us_short: $us, gb_short: $gb, ja_short: $jas, en_long: $el, ja_long: $jl, en_generic: $gen }
    };
}

pub static ZONE_NAMES: &[ZoneName] = &[
    zn!(["Asia/Tokyo"], None, None, Some(("JST", "JDT")), ("Japan Standard Time", "Japan Daylight Time"), ("日本標準時", "日本夏時間"), ("Japan Time", "Japan Time")),
    zn!(["America/New_York", "America/Detroit", "America/Toronto", "America/Indiana/Indianapolis", "America/Kentucky/Louisville", "America/Nassau"],
        Some(("EST", "EDT")), None, None, ("Eastern Standard Time", "Eastern Daylight Time"), ("アメリカ東部標準時", "アメリカ東部夏時間"), ("Eastern Time", "ET")),
    zn!(["America/Chicago", "America/Winnipeg", "America/Menominee", "America/Indiana/Knox", "America/Mexico_City"],
        Some(("CST", "CDT")), None, None, ("Central Standard Time", "Central Daylight Time"), ("アメリカ中部標準時", "アメリカ中部夏時間"), ("Central Time", "CT")),
    zn!(["America/Denver", "America/Boise", "America/Edmonton", "America/Phoenix"],
        Some(("MST", "MDT")), None, None, ("Mountain Standard Time", "Mountain Daylight Time"), ("アメリカ山地標準時", "アメリカ山地夏時間"), ("Mountain Time", "MT")),
    zn!(["America/Los_Angeles", "America/Vancouver", "America/Tijuana"],
        Some(("PST", "PDT")), None, None, ("Pacific Standard Time", "Pacific Daylight Time"), ("アメリカ太平洋標準時", "アメリカ太平洋夏時間"), ("Pacific Time", "PT")),
    zn!(["America/Anchorage", "America/Juneau", "America/Sitka", "America/Nome"],
        Some(("AKST", "AKDT")), None, None, ("Alaska Standard Time", "Alaska Daylight Time"), ("アラスカ標準時", "アラスカ夏時間"), ("Alaska Time", "AKT")),
    zn!(["Pacific/Honolulu"], Some(("HST", "HDT")), None, None, ("Hawaii-Aleutian Standard Time", "Hawaii-Aleutian Daylight Time"), ("ハワイ・アリューシャン標準時", "ハワイ・アリューシャン夏時間"), ("Hawaii-Aleutian Time", "HST")),
    zn!(["Europe/London", "Europe/Belfast", "Europe/Jersey", "Europe/Guernsey", "Europe/Isle_of_Man"],
        Some(("GMT", "GMT+1")), Some(("GMT", "BST")), None, ("Greenwich Mean Time", "British Summer Time"), ("グリニッジ標準時", "英国夏時間"), ("United Kingdom Time", "United Kingdom Time")),
    zn!(["Europe/Dublin"], Some(("GMT", "GMT+1")), Some(("GMT", "IST")), None, ("Greenwich Mean Time", "Irish Standard Time"), ("グリニッジ標準時", "アイルランド標準時"), ("Ireland Time", "Ireland Time")),
    zn!(["Europe/Paris", "Europe/Berlin", "Europe/Madrid", "Europe/Rome", "Europe/Amsterdam", "Europe/Brussels", "Europe/Vienna", "Europe/Zurich", "Europe/Stockholm", "Europe/Oslo", "Europe/Copenhagen", "Europe/Prague", "Europe/Warsaw", "Europe/Budapest", "Europe/Belgrade", "Europe/Luxembourg", "Europe/Monaco", "Africa/Tunis", "Africa/Algiers"],
        None, Some(("CET", "CEST")), None, ("Central European Standard Time", "Central European Summer Time"), ("中央ヨーロッパ標準時", "中央ヨーロッパ夏時間"), ("Central European Time", "CET")),
    zn!(["Europe/Athens", "Europe/Helsinki", "Europe/Kiev", "Europe/Kyiv", "Europe/Bucharest", "Europe/Sofia", "Europe/Riga", "Europe/Vilnius", "Europe/Tallinn", "Africa/Cairo"],
        None, Some(("EET", "EEST")), None, ("Eastern European Standard Time", "Eastern European Summer Time"), ("東ヨーロッパ標準時", "東ヨーロッパ夏時間"), ("Eastern European Time", "EET")),
    zn!(["Europe/Moscow"], None, None, None, ("Moscow Standard Time", "Moscow Summer Time"), ("モスクワ標準時", "モスクワ夏時間"), ("Moscow Time", "Moscow Time")),
    zn!(["Europe/Istanbul"], None, None, None, ("Turkey Time", "Turkey Summer Time"), ("トルコ時間", "トルコ夏時間"), ("Turkey Time", "Turkey Time")),
    zn!(["Asia/Kolkata", "Asia/Calcutta"], None, None, None, ("India Standard Time", "India Standard Time"), ("インド標準時", "インド標準時"), ("India Time", "India Time")),
    zn!(["Asia/Shanghai", "Asia/Chongqing", "Asia/Harbin", "Asia/Macau"], None, None, None, ("China Standard Time", "China Daylight Time"), ("中国標準時", "中国夏時間"), ("China Time", "China Time")),
    zn!(["Asia/Seoul"], None, None, None, ("Korean Standard Time", "Korean Daylight Time"), ("韓国標準時", "韓国夏時間"), ("Korean Time", "Korean Time")),
    zn!(["Asia/Hong_Kong"], None, None, None, ("Hong Kong Standard Time", "Hong Kong Summer Time"), ("香港標準時", "香港夏時間"), ("Hong Kong Time", "Hong Kong Time")),
    zn!(["Asia/Taipei"], None, None, None, ("Taipei Standard Time", "Taipei Daylight Time"), ("台北標準時", "台北夏時間"), ("Taipei Time", "Taipei Time")),
    zn!(["Asia/Singapore"], None, None, None, ("Singapore Standard Time", "Singapore Standard Time"), ("シンガポール標準時", "シンガポール標準時"), ("Singapore Time", "Singapore Time")),
    zn!(["Asia/Dubai"], None, None, None, ("Gulf Standard Time", "Gulf Standard Time"), ("湾岸標準時", "湾岸標準時"), ("Gulf Time", "Gulf Time")),
    zn!(["Asia/Bangkok", "Asia/Ho_Chi_Minh", "Asia/Saigon"], None, None, None, ("Indochina Time", "Indochina Time"), ("インドシナ時間", "インドシナ時間"), ("Indochina Time", "Indochina Time")),
    zn!(["Asia/Jakarta"], None, None, None, ("Western Indonesia Time", "Western Indonesia Time"), ("インドネシア西部時間", "インドネシア西部時間"), ("Western Indonesia Time", "Western Indonesia Time")),
    zn!(["Australia/Sydney", "Australia/Melbourne", "Australia/Hobart", "Australia/Canberra"], None, None, None, ("Australian Eastern Standard Time", "Australian Eastern Daylight Time"), ("オーストラリア東部標準時", "オーストラリア東部夏時間"), ("Eastern Australia Time", "Eastern Australia Time")),
    zn!(["Australia/Brisbane"], None, None, None, ("Australian Eastern Standard Time", "Australian Eastern Daylight Time"), ("オーストラリア東部標準時", "オーストラリア東部夏時間"), ("Eastern Australia Time", "Eastern Australia Time")),
    zn!(["Australia/Perth"], None, None, None, ("Australian Western Standard Time", "Australian Western Daylight Time"), ("オーストラリア西部標準時", "オーストラリア西部夏時間"), ("Western Australia Time", "Western Australia Time")),
    zn!(["Pacific/Auckland"], None, None, None, ("New Zealand Standard Time", "New Zealand Daylight Time"), ("ニュージーランド標準時", "ニュージーランド夏時間"), ("New Zealand Time", "New Zealand Time")),
    zn!(["America/Sao_Paulo"], None, None, None, ("Brasilia Standard Time", "Brasilia Summer Time"), ("ブラジリア標準時", "ブラジリア夏時間"), ("Brasilia Time", "Brasilia Time")),
    zn!(["Africa/Johannesburg"], None, None, None, ("South Africa Standard Time", "South Africa Standard Time"), ("南アフリカ標準時", "南アフリカ標準時"), ("South Africa Time", "South Africa Time")),
];

pub fn zone_name(primary: &str) -> Option<&'static ZoneName> {
    ZONE_NAMES.iter().find(|z| z.zones.contains(&primary))
}

