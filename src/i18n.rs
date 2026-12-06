fn truncate_text_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else if max_chars <= 3 {
        s.chars().take(max_chars).collect()
    } else {
        let mut out: String = s.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLang {
    Id,
    En,
    Zh,
    Es,
    Hi,
    Ar,
    Pt,
    Ru,
    Ja,
    Fr,
    De,
    Ko,
}

impl UiLang {
    pub fn all() -> &'static [UiLang] {
        &[
            Self::Id,
            Self::En,
            Self::Zh,
            Self::Es,
            Self::Hi,
            Self::Ar,
            Self::Pt,
            Self::Ru,
            Self::Ja,
            Self::Fr,
            Self::De,
            Self::Ko,
        ]
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::En => "en",
            Self::Zh => "zh",
            Self::Es => "es",
            Self::Hi => "hi",
            Self::Ar => "ar",
            Self::Pt => "pt",
            Self::Ru => "ru",
            Self::Ja => "ja",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Ko => "ko",
        }
    }

    pub fn menu_label(&self) -> &'static str {
        match self {
            Self::Id => "Bahasa Indonesia",
            Self::En => "English",
            Self::Zh => "Chinese (中文)",
            Self::Es => "Spanish (Español)",
            Self::Hi => "Hindi (हिन्दी)",
            Self::Ar => "Arabic (العربية)",
            Self::Pt => "Portuguese (Português)",
            Self::Ru => "Russian (Русский)",
            Self::Ja => "Japanese (日本語)",
            Self::Fr => "French (Français)",
            Self::De => "German (Deutsch)",
            Self::Ko => "Korean (한국어)",
        }
    }

    pub fn native_name(&self) -> &'static str {
        match self {
            Self::Id => "Bahasa Indonesia",
            Self::En => "English",
            Self::Zh => "中文 (简体)",
            Self::Es => "Español",
            Self::Hi => "हिन्दी",
            Self::Ar => "العربية",
            Self::Pt => "Português",
            Self::Ru => "Русский",
            Self::Ja => "日本語",
            Self::Fr => "Français",
            Self::De => "Deutsch",
            Self::Ko => "한국어",
        }
    }

    pub fn from_code(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_lowercase().replace('_', "-");
        match norm.as_str() {
            "id" | "ind" | "indonesia" | "indonesian" | "bahasa" | "bahasa indonesia" => Some(Self::Id),
            "en" | "eng" | "english" | "en-us" | "en-gb" => Some(Self::En),
            "zh" | "zh-cn" | "zh-tw" | "cn" | "chinese" | "mandarin" => Some(Self::Zh),
            "es" | "spa" | "spanish" | "espanol" | "español" => Some(Self::Es),
            "hi" | "hin" | "hindi" => Some(Self::Hi),
            "ar" | "ara" | "arabic" => Some(Self::Ar),
            "pt" | "pt-br" | "pt-pt" | "por" | "portuguese" | "portugues" | "português" => Some(Self::Pt),
            "ru" | "rus" | "russian" => Some(Self::Ru),
            "ja" | "jp" | "jpn" | "japanese" => Some(Self::Ja),
            "fr" | "fra" | "fre" | "french" | "francais" | "français" => Some(Self::Fr),
            "de" | "deu" | "ger" | "german" | "deutsch" => Some(Self::De),
            "ko" | "kr" | "kor" | "korean" => Some(Self::Ko),
            _ => None,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::all().get(idx).copied().unwrap_or(Self::Id)
    }

    pub fn index(&self) -> usize {
        Self::all().iter().position(|l| l == self).unwrap_or(0)
    }

    pub fn ai_reply_directive(&self) -> &'static str {
        match self {
            Self::Id => "Bahasa antarmuka pengguna: Bahasa Indonesia. Jawab dalam Bahasa Indonesia kecuali pengguna meminta bahasa lain.",
            Self::En => "User interface language: English. Reply in English unless the user explicitly writes in or requests another language.",
            Self::Zh => "用户界面语言：简体中文。请使用简体中文回复，除非用户明确使用或要求其他语言。",
            Self::Es => "Idioma de la interfaz: Español. Responde en español salvo que el usuario escriba o pida otro idioma.",
            Self::Hi => "उपयोगकर्ता भाषा: हिन्दी। जब तक उपयोगकर्ता किसी अन्य भाषा का अनुरोध न करे, हिन्दी में उत्तर दें।",
            Self::Ar => "لغة واجهة المستخدم: العربية. أجب باللغة العربية ما لم يطلب المستخدم لغة أخرى صراحةً.",
            Self::Pt => "Idioma da interface: Português. Responda em português, a menos que o usuário escreva ou solicite outro idioma.",
            Self::Ru => "Язык интерфейса: Русский. Отвечайте на русском языке, если пользователь явно не использует и не просит другой язык.",
            Self::Ja => "UI言語: 日本語。ユーザーが別の言語を指定しない限り、日本語で回答してください。",
            Self::Fr => "Langue de l'interface : Français. Répondez en français sauf si l'utilisateur écrit dans une autre langue ou la demande.",
            Self::De => "Benutzersprache: Deutsch. Antworte auf Deutsch, sofern der Nutzer nicht ausdrücklich eine andere Sprache verwendet oder wünscht.",
            Self::Ko => "사용자 언어: 한국어. 사용자가 다른 언어를 명시적으로 요청하지 않는 한 한국어로 답변하세요.",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum TextKey {
    Tagline,
    WorkspaceTitle,
    ConversationTitle,
    SessionWord,
    NewSessionIdle,
    ActiveSessionLabel,
    ModelApiLabel,
    ModePermLabel,
    ContextWebLabel,
    QuickCommandsLabel,
    KeyAvailable,
    KeyMissing,
    Processing,
    WorkingDefault,
    InterruptLabel,
    InterruptConfirm,
    QueueWord,
    ForceWord,
    CopyAllLabel,
    LanguageModalTitle,
    LanguageModalSubtitle,
    LanguageFooterSave,
    LanguageFooterClose,
    PermLabel,
    HintAtFile,
    HintSlashCmd,
    HintTabMode,
    HintCtrlY,
    HintCtrlO,
    HintCtrlU,
    HintCtrlP,
}

pub fn tr(lang: UiLang, key: TextKey) -> &'static str {
    match key {
        TextKey::Tagline => match lang {
            UiLang::Id => "Asisten Terminal, Riset Web & Grounding Dokumen",
            UiLang::En => "Terminal Coding Assistant, Web Research & Document Grounding",
            UiLang::Zh => "终端编程助手、网页检索与本地文档索引",
            UiLang::Es => "Asistente Terminal, Búsqueda Web y Documentos Locales",
            UiLang::Hi => "टर्मिनल कोडिंग सहायक, वेब खोज और स्थानीय दस्तावेज़ ग्राउंडिंग",
            UiLang::Ar => "مساعد الطرفية للبرمجة والبحث والمستندات المحلية",
            UiLang::Pt => "Assistente Terminal, Pesquisa Web e Documentos Locais",
            UiLang::Ru => "Терминальный ИИ-помощник для кода, веба и документов",
            UiLang::Ja => "コード支援・Web検索・ローカル文書対応ターミナルAI",
            UiLang::Fr => "Assistant Terminal Code, Recherche Web et Documents Locaux",
            UiLang::De => "Terminal-Assistent für Code, Websuche und lokale Dokumente",
            UiLang::Ko => "코드 지원·웹 검색·로컬 문서 그라운딩 터미널 에이전트",
        },
        TextKey::WorkspaceTitle => match lang {
            UiLang::Id => "Lembar Kerja",
            UiLang::En => "Workspace",
            UiLang::Zh => "工作区",
            UiLang::Es => "Espacio de trabajo",
            UiLang::Hi => "कार्यक्षेत्र",
            UiLang::Ar => "مساحة العمل",
            UiLang::Pt => "Espaço de trabalho",
            UiLang::Ru => "Рабочая область",
            UiLang::Ja => "ワークスペース",
            UiLang::Fr => "Espace de travail",
            UiLang::De => "Arbeitsbereich",
            UiLang::Ko => "작업 공간",
        },
        TextKey::ConversationTitle => match lang {
            UiLang::Id => "Catatan Percakapan",
            UiLang::En => "Conversation",
            UiLang::Zh => "对话记录",
            UiLang::Es => "Conversación",
            UiLang::Hi => "वार्तालाप",
            UiLang::Ar => "المحادثة",
            UiLang::Pt => "Conversa",
            UiLang::Ru => "Диалог",
            UiLang::Ja => "会話履歴",
            UiLang::Fr => "Conversation",
            UiLang::De => "Unterhaltung",
            UiLang::Ko => "대화 기록",
        },
        TextKey::SessionWord => match lang {
            UiLang::Id => "Sesi",
            UiLang::En => "Session",
            UiLang::Zh => "会话",
            UiLang::Es => "Sesión",
            UiLang::Hi => "सत्र",
            UiLang::Ar => "جلسة",
            UiLang::Pt => "Sessão",
            UiLang::Ru => "Сессия",
            UiLang::Ja => "セッション",
            UiLang::Fr => "Session",
            UiLang::De => "Sitzung",
            UiLang::Ko => "세션",
        },
        TextKey::NewSessionIdle => match lang {
            UiLang::Id => "(Sesi Baru - menanti prompt)",
            UiLang::En => "(New Session - waiting for prompt)",
            UiLang::Zh => "（新会话 - 等待输入）",
            UiLang::Es => "(Nueva sesión - esperando instrucción)",
            UiLang::Hi => "(नया सत्र - प्रॉम्प्ट की प्रतीक्षा)",
            UiLang::Ar => "(جلسة جديدة - في انتظار الأمر)",
            UiLang::Pt => "(Nova sessão - aguardando prompt)",
            UiLang::Ru => "(Новая сессия - ожидание запроса)",
            UiLang::Ja => "（新規セッション - 入力待ち）",
            UiLang::Fr => "(Nouvelle session - en attente)",
            UiLang::De => "(Neue Sitzung - warte auf Eingabe)",
            UiLang::Ko => "(새 세션 - 프롬프트 대기 중)",
        },
        TextKey::ActiveSessionLabel => match lang {
            UiLang::Id => "Sesi Aktif",
            UiLang::En => "Active Session",
            UiLang::Zh => "当前会话",
            UiLang::Es => "Sesión Activa",
            UiLang::Hi => "सक्रिय सत्र",
            UiLang::Ar => "الجلسة النشطة",
            UiLang::Pt => "Sessão Ativa",
            UiLang::Ru => "Активная сессия",
            UiLang::Ja => "現在のセッション",
            UiLang::Fr => "Session Active",
            UiLang::De => "Aktive Sitzung",
            UiLang::Ko => "활성 세션",
        },
        TextKey::ModelApiLabel => match lang {
            UiLang::Id => "Model & API",
            UiLang::En => "Model & API",
            UiLang::Zh => "模型与 API",
            UiLang::Es => "Modelo y API",
            UiLang::Hi => "मॉडल और API",
            UiLang::Ar => "النموذج و API",
            UiLang::Pt => "Modelo e API",
            UiLang::Ru => "Модель и API",
            UiLang::Ja => "モデル & API",
            UiLang::Fr => "Modèle et API",
            UiLang::De => "Modell & API",
            UiLang::Ko => "모델 및 API",
        },
        TextKey::ModePermLabel => match lang {
            UiLang::Id => "Mode & Izin",
            UiLang::En => "Mode & Perm",
            UiLang::Zh => "模式与权限",
            UiLang::Es => "Modo y Perm",
            UiLang::Hi => "मोड और अनुमति",
            UiLang::Ar => "الوضع والإذن",
            UiLang::Pt => "Modo e Perm",
            UiLang::Ru => "Режим и права",
            UiLang::Ja => "モードと権限",
            UiLang::Fr => "Mode & Perm",
            UiLang::De => "Modus & Recht",
            UiLang::Ko => "모드 및 권한",
        },
        TextKey::ContextWebLabel => match lang {
            UiLang::Id => "Konteks & Web",
            UiLang::En => "Context & Web",
            UiLang::Zh => "上下文与联网",
            UiLang::Es => "Contexto y Web",
            UiLang::Hi => "संदर्भ और वेब",
            UiLang::Ar => "السياق والويب",
            UiLang::Pt => "Contexto e Web",
            UiLang::Ru => "Контекст и веб",
            UiLang::Ja => "文脈・Web検索",
            UiLang::Fr => "Contexte & Web",
            UiLang::De => "Kontext & Web",
            UiLang::Ko => "컨텍스트 및 웹",
        },
        TextKey::QuickCommandsLabel => match lang {
            UiLang::Id => "Perintah Cepat",
            UiLang::En => "Quick Commands",
            UiLang::Zh => "常用命令",
            UiLang::Es => "Comandos Rápidos",
            UiLang::Hi => "त्वरित कमांड",
            UiLang::Ar => "أوامر سريعة",
            UiLang::Pt => "Comandos Rápidos",
            UiLang::Ru => "Быстрые команды",
            UiLang::Ja => "クイックコマンド",
            UiLang::Fr => "Commandes Rapides",
            UiLang::De => "Schnellbefehle",
            UiLang::Ko => "빠른 명령",
        },
        TextKey::KeyAvailable => match lang {
            UiLang::Id => "● Tersedia",
            UiLang::En => "● Ready",
            UiLang::Zh => "● 已就绪",
            UiLang::Es => "● Listo",
            UiLang::Hi => "● तैयार",
            UiLang::Ar => "● جاهز",
            UiLang::Pt => "● Pronto",
            UiLang::Ru => "● Готово",
            UiLang::Ja => "● 利用可能",
            UiLang::Fr => "● Prêt",
            UiLang::De => "● Bereit",
            UiLang::Ko => "● 준비됨",
        },
        TextKey::KeyMissing => match lang {
            UiLang::Id => "✖ API Key Belum Diset",
            UiLang::En => "✖ API Key Not Set",
            UiLang::Zh => "✖ 未配置 API 密钥",
            UiLang::Es => "✖ API Key sin configurar",
            UiLang::Hi => "✖ API कुंजी सेट नहीं है",
            UiLang::Ar => "✖ مفتاح API غير مُعيّن",
            UiLang::Pt => "✖ Chave API não definida",
            UiLang::Ru => "✖ API-ключ не задан",
            UiLang::Ja => "✖ APIキー未設定",
            UiLang::Fr => "✖ Clé API manquante",
            UiLang::De => "✖ API-Schlüssel fehlt",
            UiLang::Ko => "✖ API 키 미설정",
        },
        TextKey::Processing => match lang {
            UiLang::Id => "Memproses",
            UiLang::En => "Processing",
            UiLang::Zh => "处理中",
            UiLang::Es => "Procesando",
            UiLang::Hi => "प्रोसेसिंग",
            UiLang::Ar => "جارٍ المعالجة",
            UiLang::Pt => "Processando",
            UiLang::Ru => "Обработка",
            UiLang::Ja => "処理中",
            UiLang::Fr => "Traitement",
            UiLang::De => "Verarbeitung",
            UiLang::Ko => "처리 중",
        },
        TextKey::WorkingDefault => match lang {
            UiLang::Id => "sedang menyusun jawaban",
            UiLang::En => "preparing response",
            UiLang::Zh => "正在生成回复",
            UiLang::Es => "preparando respuesta",
            UiLang::Hi => "उत्तर तैयार किया जा रहा है",
            UiLang::Ar => "جارٍ إعداد الرد",
            UiLang::Pt => "preparando resposta",
            UiLang::Ru => "подготовка ответа",
            UiLang::Ja => "回答を作成中",
            UiLang::Fr => "préparation de la réponse",
            UiLang::De => "Antwort wird erstellt",
            UiLang::Ko => "응답 생성 중",
        },
        TextKey::InterruptLabel => match lang {
            UiLang::Id => "interrupt",
            UiLang::En => "interrupt",
            UiLang::Zh => "中断",
            UiLang::Es => "interrumpir",
            UiLang::Hi => "रोकें",
            UiLang::Ar => "إيقاف",
            UiLang::Pt => "interromper",
            UiLang::Ru => "прервать",
            UiLang::Ja => "中断",
            UiLang::Fr => "interrompre",
            UiLang::De => "abbrechen",
            UiLang::Ko => "중단",
        },
        TextKey::InterruptConfirm => match lang {
            UiLang::Id => "tekan lagi untuk batal",
            UiLang::En => "again to interrupt",
            UiLang::Zh => "再按一次中断",
            UiLang::Es => "pulsa otra vez",
            UiLang::Hi => "रद्द करने को फिर दबाएं",
            UiLang::Ar => "اضغط مجدداً للإلغاء",
            UiLang::Pt => "pressione novamente",
            UiLang::Ru => "нажмите ещё раз",
            UiLang::Ja => "もう一度で中断",
            UiLang::Fr => "appuyer à nouveau",
            UiLang::De => "erneut drücken",
            UiLang::Ko => "다시 누르면 중단",
        },
        TextKey::QueueWord => match lang {
            UiLang::Id => "antri",
            UiLang::En => "queue",
            UiLang::Zh => "排队",
            UiLang::Es => "encolar",
            UiLang::Hi => "कतार",
            UiLang::Ar => "قائمة",
            UiLang::Pt => "fila",
            UiLang::Ru => "в очередь",
            UiLang::Ja => "予約",
            UiLang::Fr => "file",
            UiLang::De => "wartend",
            UiLang::Ko => "대기열",
        },
        TextKey::ForceWord => match lang {
            UiLang::Id => "paksa",
            UiLang::En => "force",
            UiLang::Zh => "强制",
            UiLang::Es => "forzar",
            UiLang::Hi => "तुरंत",
            UiLang::Ar => "إجبار",
            UiLang::Pt => "forçar",
            UiLang::Ru => "сейчас",
            UiLang::Ja => "即時",
            UiLang::Fr => "forcer",
            UiLang::De => "sofort",
            UiLang::Ko => "강제",
        },
        TextKey::CopyAllLabel => match lang {
            UiLang::Id => "Salin Semua",
            UiLang::En => "Copy All",
            UiLang::Zh => "复制全部",
            UiLang::Es => "Copiar todo",
            UiLang::Hi => "सभी कॉपी करें",
            UiLang::Ar => "نسخ الكل",
            UiLang::Pt => "Copiar tudo",
            UiLang::Ru => "Копировать всё",
            UiLang::Ja => "すべてコピー",
            UiLang::Fr => "Tout copier",
            UiLang::De => "Alles kopieren",
            UiLang::Ko => "전체 복사",
        },
        TextKey::LanguageModalTitle => match lang {
            UiLang::Id => "Pengaturan Bahasa (Settings · Language)",
            UiLang::En => "Language Settings",
            UiLang::Zh => "语言设置 (Language Settings)",
            UiLang::Es => "Configuración de Idioma",
            UiLang::Hi => "भाषा सेटिंग्स (Language Settings)",
            UiLang::Ar => "إعدادات اللغة (Language Settings)",
            UiLang::Pt => "Configurações de Idioma",
            UiLang::Ru => "Настройки языка (Language)",
            UiLang::Ja => "言語設定 (Language Settings)",
            UiLang::Fr => "Paramètres de langue",
            UiLang::De => "Spracheinstellungen",
            UiLang::Ko => "언어 설정 (Language Settings)",
        },
        TextKey::LanguageModalSubtitle => match lang {
            UiLang::Id => "Pilih bahasa tampilan TUI & respons AI. Tersimpan otomatis ke config.toml.",
            UiLang::En => "Choose UI display & AI response language. Saved automatically to config.toml.",
            UiLang::Zh => "选择界面显示与 AI 回复语言，将自动保存至 config.toml。",
            UiLang::Es => "Elige el idioma de la interfaz y respuestas IA (guardado en config.toml).",
            UiLang::Hi => "इंटरफ़ेस और AI उत्तर की भाषा चुनें (config.toml में सहेजा जाएगा)।",
            UiLang::Ar => "اختر لغة الواجهة وردود الذكاء الاصطناعي (يُحفظ في config.toml).",
            UiLang::Pt => "Escolha o idioma da interface e da IA (salvo em config.toml).",
            UiLang::Ru => "Выберите язык интерфейса и ответов ИИ (сохраняется в config.toml).",
            UiLang::Ja => "UI表示とAI回答の言語を選択（config.tomlに自動保存）。",
            UiLang::Fr => "Choisissez la langue d'interface et de réponse IA (enregistrée dans config.toml).",
            UiLang::De => "Wähle UI- und KI-Antwortsprache (automatisch in config.toml gespeichert).",
            UiLang::Ko => "UI 및 AI 응답 언어를 선택하세요 (config.toml에 자동 저장).",
        },
        TextKey::LanguageFooterSave => match lang {
            UiLang::Id => "simpan bahasa",
            UiLang::En => "apply language",
            UiLang::Zh => "应用语言",
            UiLang::Es => "guardar idioma",
            UiLang::Hi => "भाषा लागू करें",
            UiLang::Ar => "حفظ اللغة",
            UiLang::Pt => "aplicar idioma",
            UiLang::Ru => "применить",
            UiLang::Ja => "言語を適用",
            UiLang::Fr => "appliquer",
            UiLang::De => "speichern",
            UiLang::Ko => "언어 적용",
        },
        TextKey::LanguageFooterClose => match lang {
            UiLang::Id => "tutup",
            UiLang::En => "close",
            UiLang::Zh => "关闭",
            UiLang::Es => "cerrar",
            UiLang::Hi => "बंद करें",
            UiLang::Ar => "إغلاق",
            UiLang::Pt => "fechar",
            UiLang::Ru => "закрыть",
            UiLang::Ja => "閉じる",
            UiLang::Fr => "fermer",
            UiLang::De => "schließen",
            UiLang::Ko => "닫기",
        },
        TextKey::PermLabel => match lang {
            UiLang::Id => "Izin",
            UiLang::En => "Perm",
            UiLang::Zh => "权限",
            UiLang::Es => "Perm",
            UiLang::Hi => "अनुमति",
            UiLang::Ar => "الإذن",
            UiLang::Pt => "Perm",
            UiLang::Ru => "Права",
            UiLang::Ja => "権限",
            UiLang::Fr => "Perm",
            UiLang::De => "Recht",
            UiLang::Ko => "권한",
        },
        TextKey::HintAtFile => match lang {
            UiLang::Id => "file",
            UiLang::En => "file",
            _ => "file",
        },
        TextKey::HintSlashCmd => match lang {
            UiLang::Id => "perintah",
            UiLang::En => "cmds",
            UiLang::Zh => "命令",
            UiLang::Es => "comandos",
            UiLang::Ja => "コマンド",
            UiLang::Ko => "명령",
            _ => "cmds",
        },
        TextKey::HintTabMode => match lang {
            UiLang::Id => "mode",
            _ => "mode",
        },
        TextKey::HintCtrlY => match lang {
            UiLang::Id => "salin",
            UiLang::En => "copy",
            UiLang::Zh => "复制",
            UiLang::Es => "copiar",
            UiLang::Fr => "copier",
            UiLang::De => "kopieren",
            UiLang::Pt => "copiar",
            UiLang::Ru => "копир.",
            UiLang::Ja => "コピー",
            UiLang::Ko => "복사",
            _ => "copy",
        },
        TextKey::HintCtrlO => match lang {
            UiLang::Id => "izin",
            UiLang::En => "perms",
            _ => "perms",
        },
        TextKey::HintCtrlU => "token",
        TextKey::HintCtrlP => match lang {
            UiLang::Id => "menu",
            _ => "menu",
        },
    }
}

pub fn fmt_preparing_context(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Id => "Menyiapkan konteks & lampiran dokumen...",
        UiLang::En => "Preparing context & document attachments...",
        UiLang::Zh => "正在准备上下文与文档附件...",
        UiLang::Es => "Preparando contexto y archivos adjuntos...",
        UiLang::Hi => "संदर्भ और दस्तावेज़ संलग्नक तैयार हो रहे हैं...",
        UiLang::Ar => "جارٍ تجهيز السياق والمرفقات...",
        UiLang::Pt => "Preparando contexto e anexos de documentos...",
        UiLang::Ru => "Подготовка контекста и вложений...",
        UiLang::Ja => "コンテキストと添付ファイルを準備中...",
        UiLang::Fr => "Préparation du contexte et des pièces jointes...",
        UiLang::De => "Kontext und Dokumentanhänge werden vorbereitet...",
        UiLang::Ko => "컨텍스트 및 문서 첨부 파일 준비 중...",
    }
}

pub fn fmt_calling_provider(lang: UiLang, provider: &str, model: &str, iter: usize) -> String {
    let m = truncate_text_chars(model, 36);
    match lang {
        UiLang::Id => format!("Menghubungi {} ({}) [langkah {}]...", provider, m, iter),
        UiLang::En => format!("Contacting {} ({}) [step {}]...", provider, m, iter),
        UiLang::Zh => format!("正在请求 {} ({}) [第 {} 步]...", provider, m, iter),
        UiLang::Es => format!("Consultando {} ({}) [paso {}]...", provider, m, iter),
        UiLang::Hi => format!("{} ({}) से संपर्क किया जा रहा है [चरण {}]...", provider, m, iter),
        UiLang::Ar => format!("جارٍ الاتصال بـ {} ({}) [خطوة {}]...", provider, m, iter),
        UiLang::Pt => format!("Consultando {} ({}) [passo {}]...", provider, m, iter),
        UiLang::Ru => format!("Запрос к {} ({}) [шаг {}]...", provider, m, iter),
        UiLang::Ja => format!("{} ({}) に問い合わせ中 [ステップ {}]...", provider, m, iter),
        UiLang::Fr => format!("Requête vers {} ({}) [étape {}]...", provider, m, iter),
        UiLang::De => format!("Anfrage an {} ({}) [Schritt {}]...", provider, m, iter),
        UiLang::Ko => format!("{} ({}) 호출 중 [단계 {}]...", provider, m, iter),
    }
}

pub fn fmt_discovering_models(lang: UiLang, provider: &str) -> String {
    match lang {
        UiLang::Id => format!("Memeriksa model live di {}...", provider),
        UiLang::En => format!("Probing live models on {}...", provider),
        UiLang::Zh => format!("正在获取 {} 的可用模型列表...", provider),
        UiLang::Es => format!("Buscando modelos disponibles en {}...", provider),
        UiLang::Ja => format!("{} の利用可能モデルを取得中...", provider),
        UiLang::Ko => format!("{} 의 사용 가능한 모델 조회 중...", provider),
        _ => format!("Checking available models on {}...", provider),
    }
}

pub fn fmt_failover_trying(lang: UiLang, provider: &str, model: &str) -> String {
    let m = truncate_text_chars(model, 32);
    match lang {
        UiLang::Id => format!("Failover -> mencoba {} ({})...", provider, m),
        UiLang::En => format!("Failover -> trying {} ({})...", provider, m),
        UiLang::Zh => format!("故障切换 -> 尝试 {} ({})...", provider, m),
        UiLang::Es => format!("Failover -> intentando {} ({})...", provider, m),
        UiLang::Ja => format!("フェイルオーバー -> {} ({}) を試行中...", provider, m),
        UiLang::Ko => format!("페일오버 -> {} ({}) 시도 중...", provider, m),
        _ => format!("Failover -> trying {} ({})...", provider, m),
    }
}

pub fn fmt_running_tool(lang: UiLang, tool: &str, detail: &str) -> String {
    let target = if detail.is_empty() {
        tool.to_string()
    } else {
        format!("{}: {}", tool, truncate_text_chars(detail, 42))
    };
    match lang {
        UiLang::Id => format!("Menjalankan perkakas {}...", target),
        UiLang::En => format!("Running tool {}...", target),
        UiLang::Zh => format!("正在执行工具 {}...", target),
        UiLang::Es => format!("Ejecutando herramienta {}...", target),
        UiLang::Hi => format!("टूल {} चल रहा है...", target),
        UiLang::Ar => format!("جارٍ تشغيل الأداة {}...", target),
        UiLang::Pt => format!("Executando ferramenta {}...", target),
        UiLang::Ru => format!("Выполнение инструмента {}...", target),
        UiLang::Ja => format!("ツール実行中: {}...", target),
        UiLang::Fr => format!("Exécution de l'outil {}...", target),
        UiLang::De => format!("Werkzeug wird ausgeführt: {}...", target),
        UiLang::Ko => format!("도구 실행 중: {}...", target),
    }
}

pub fn fmt_waiting_confirm(lang: UiLang, tool: &str) -> String {
    match lang {
        UiLang::Id => format!("Menunggu konfirmasi pengguna untuk {}...", tool),
        UiLang::En => format!("Waiting for user confirmation ({})...", tool),
        UiLang::Zh => format!("等待用户确认操作 ({})...", tool),
        UiLang::Es => format!("Esperando confirmación del usuario ({})...", tool),
        UiLang::Ja => format!("ユーザー確認待ち ({})...", tool),
        UiLang::Ko => format!("사용자 승인 대기 중 ({})...", tool),
        _ => format!("Waiting for user confirmation ({})...", tool),
    }
}

pub fn fmt_language_saved(lang: UiLang) -> String {
    match lang {
        UiLang::Id => format!("✔ Bahasa diubah ke **{}** (`{}`) dan disimpan permanen.", lang.menu_label(), lang.code()),
        UiLang::En => format!("✔ Language changed to **{}** (`{}`) and saved permanently.", lang.menu_label(), lang.code()),
        UiLang::Zh => format!("✔ 语言已切换为 **{}** (`{}`) 并永久保存。", lang.menu_label(), lang.code()),
        UiLang::Es => format!("✔ Idioma cambiado a **{}** (`{}`) y guardado.", lang.menu_label(), lang.code()),
        UiLang::Hi => format!("✔ भाषा **{}** (`{}`) पर सेट और सहेजी गई।", lang.menu_label(), lang.code()),
        UiLang::Ar => format!("✔ تم تغيير اللغة إلى **{}** (`{}`) وحفظها.", lang.menu_label(), lang.code()),
        UiLang::Pt => format!("✔ Idioma alterado para **{}** (`{}`) e salvo.", lang.menu_label(), lang.code()),
        UiLang::Ru => format!("✔ Язык переключён на **{}** (`{}`) и сохранён.", lang.menu_label(), lang.code()),
        UiLang::Ja => format!("✔ 言語を **{}** (`{}`) に変更して保存しました。", lang.menu_label(), lang.code()),
        UiLang::Fr => format!("✔ Langue changée en **{}** (`{}`) et enregistrée.", lang.menu_label(), lang.code()),
        UiLang::De => format!("✔ Sprache auf **{}** (`{}`) geändert und gespeichert.", lang.menu_label(), lang.code()),
        UiLang::Ko => format!("✔ 언어가 **{}** (`{}`)로 변경되어 저장되었습니다.", lang.menu_label(), lang.code()),
    }
}
