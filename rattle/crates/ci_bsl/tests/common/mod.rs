//! Временная папка, мини-конфигурация и генератор случайных чисел.
#![allow(dead_code)]

use ci_base::hash::sha256;
use ci_base::index::Index;
use ci_bsl::Bsl;
use ci_json::Json;
use ci_words::pages::{PageWriter, Pages};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const ORDINARY_HANDLER: &str = "e1692cc2-605b-4535-84dd-28440238746c";

fn block(data: &[u8], room: usize) -> Vec<u8> {
    let mut out = format!("\r\n{:08x} {room:08x} 7fffffff \r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.resize(31 + room, 0);
    out
}

/// Контейнер `Form.bin` в раскладке Конфигуратора: оглавление и документы.
fn container(documents: &[(&str, &str)]) -> Vec<u8> {
    let (mut contents, mut body) = (Vec::new(), Vec::new());
    for (name, text) in documents {
        let mut header = vec![0; 20];
        header.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        header.extend([0; 4]);
        for data in [&header[..], text.as_bytes()] {
            contents.extend(((16 + 31 + 512 + body.len()) as u32).to_le_bytes());
            body.extend(block(data, data.len()));
        }
        contents.extend(0x7FFF_FFFFu32.to_le_bytes());
    }
    let mut out = vec![0xFF, 0xFF, 0xFF, 0x7F, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend(block(&contents, 512));
    out.extend(body);
    out
}

pub struct Folder {
    pub root: PathBuf,
}

impl Folder {
    pub fn new() -> Folder {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ci_bsl-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Folder {
            root: std::fs::canonicalize(&root).unwrap(),
        }
    }

    /// Мини-конфигурация из `rattle/scripts/acceptance.py` и файлы, которых нет в индексе.
    pub fn sample() -> Folder {
        let folder = Folder::new();
        for (name, text) in FILES {
            folder.write(name, text.as_bytes());
            folder.date(name, 1_600_000_000);
        }
        folder
    }

    pub fn path(&self, name: &str) -> String {
        self.root.join(name).to_str().unwrap().to_string()
    }

    pub fn text(&self) -> String {
        self.root.to_str().unwrap().to_string()
    }

    pub fn write(&self, name: &str, bytes: &[u8]) {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }

    /// Модуль: у обычной формы он лежит в контейнере вместе с разметкой, где событие ведёт
    /// к процедуре `handler`.
    pub fn write_module(&self, name: &str, text: &str, handler: &str) {
        if !ci_base::form_bin::is_form_bin(name) {
            return self.write(name, text.as_bytes());
        }
        let layout = format!("{{27,{{70001,{ORDINARY_HANDLER},{{3,\"{handler}\",{{1}}}}}}}}");
        self.write(
            name,
            &container(&[("form", layout.as_str()), ("module", text)]),
        );
    }

    /// Файл появляется сразу целиком.
    pub fn replace(&self, name: &str, bytes: &[u8]) {
        let temporary = format!("{}.tmp", self.text());
        std::fs::write(&temporary, bytes).unwrap();
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::rename(&temporary, &path).unwrap();
    }

    pub fn remove(&self, name: &str) {
        std::fs::remove_file(self.root.join(name)).unwrap();
    }

    /// Старому файлу верят по размеру и времени, не читая.
    pub fn date(&self, name: &str, seconds: u64) {
        let file = std::fs::File::options()
            .write(true)
            .open(self.root.join(name))
            .unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    pub fn index(&self) -> Index {
        ci_index::build_index(&self.text(), &ci_index::default_options()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// xorshift64*: последовательность одна и та же при каждом запуске.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

pub fn open(index: &Index, root: &str) -> Bsl {
    ci_bsl::open(index, root).unwrap()
}

/// Файл `bsl.rattle` с правкой данных и оглавления, но с верными суммами.
pub fn forged(file: &str, edit: fn(&mut Vec<u8>, &mut Vec<u8>)) -> Vec<u8> {
    let pages = Pages::from_file(std::fs::File::open(file).unwrap()).unwrap();
    let mut head = pages.head().unwrap();
    let mut body = pages.read(0, pages.len() as usize - head.len()).unwrap();
    edit(&mut body, &mut head);
    let mut pages = PageWriter::to_memory();
    pages.put(&body).unwrap();
    pages.finish(&head, sha256).unwrap().1
}

/// Одни ли и те же таблицы.
pub fn same(a: &Bsl, b: &Bsl) -> bool {
    a.data() == &b.data().to_data()
}

/// Исходный текст файла мини-конфигурации.
pub fn sample_text(name: &str) -> &'static str {
    for (known, text) in FILES {
        if known == name {
            return text;
        }
    }
    panic!("нет файла {name}");
}

pub fn args(text: &str) -> Json {
    Json::parse(text).unwrap()
}

pub const MODULE: &str = "CommonModules/OrderService/Ext/Module.bsl";
pub const DUMP_INFO: &str = "ConfigDumpInfo.xml";
pub const RIGHTS: &str = "Roles/Manager/Ext/Rights.xml";

pub const FILES: [(&str, &str); 15] = [
    (
        "Configuration.xml",
        "<MetaDataObject><Configuration><ChildObjects><Catalog>Customer</Catalog>\
         <Document>SalesOrder</Document><CommonModule>OrderService</CommonModule>\
         <EventSubscription>OrderWrite</EventSubscription>\
         <CommonTemplate>Sales</CommonTemplate></ChildObjects></Configuration></MetaDataObject>",
    ),
    (
        DUMP_INFO,
        "<ConfigDumpInfo><ConfigVersions><Metadata name=\"CommonModule.OrderService\" id=\"om\" \
         configVersion=\"aa11\"/></ConfigVersions></ConfigDumpInfo>",
    ),
    (
        "Catalogs/Customer.xml",
        "<MetaDataObject xmlns:v8=\"http://v8.1c.ru/8.3/data/core\"><Catalog uuid=\"customer\">\
         <Properties><Name>Customer</Name></Properties><ChildObjects><Attribute uuid=\"boss\">\
         <Properties><Name>Boss</Name><Type><v8:Type>cfg:CatalogRef.Customer</v8:Type></Type>\
         </Properties></Attribute></ChildObjects></Catalog></MetaDataObject>",
    ),
    (
        "Documents/SalesOrder.xml",
        "<MetaDataObject xmlns:v8=\"http://v8.1c.ru/8.3/data/core\"><Document uuid=\"order\">\
         <Properties><Name>SalesOrder</Name><Posting>Allow</Posting></Properties><ChildObjects>\
         <Attribute uuid=\"who\"><Properties><Name>Customer</Name>\
         <Type><v8:Type>cfg:CatalogRef.Customer</v8:Type></Type></Properties></Attribute>\
         <Form>OrderForm</Form></ChildObjects></Document></MetaDataObject>",
    ),
    (
        "Documents/SalesOrder/Forms/OrderForm/Ext/Form.xml",
        "<Form uuid=\"form\"><Events><Event name=\"OnOpen\">OnOpen</Event></Events></Form>",
    ),
    (
        "Documents/SalesOrder/Forms/OrderForm/Ext/Form/Module.bsl",
        "&НаСервере\nПроцедура OnOpen()\n    OrderService.ProcessOrder();\nКонецПроцедуры\n",
    ),
    (
        "Documents/SalesOrder/Ext/ObjectModule.bsl",
        "Процедура BeforeWrite(Cancel)\n    OrderService.ProcessOrder();\nКонецПроцедуры\n",
    ),
    (
        MODULE,
        "Процедура ProcessOrder() Экспорт\n    SaveOrder();\nКонецПроцедуры\n\n\
         Процедура SaveOrder() Экспорт\n    Элемент = Справочники.Customer.СоздатьЭлемент();\n\
         КонецПроцедуры\n\nПроцедура OnOrderWrite(Source, Refusal) Экспорт\n    ProcessOrder();\n\
         КонецПроцедуры\n",
    ),
    (
        "CommonModules/OrderService.xml",
        "<MetaDataObject><CommonModule uuid=\"om\"><Properties><Name>OrderService</Name>\
         <Server>true</Server></Properties></CommonModule></MetaDataObject>",
    ),
    (
        "EventSubscriptions/OrderWrite.xml",
        "<MetaDataObject xmlns:v8=\"http://v8.1c.ru/8.3/data/core\"><EventSubscription>\
         <Properties><Name>OrderWrite</Name><Source><v8:Type>cfg:DocumentObject.SalesOrder</v8:Type>\
         </Source><Event>BeforeWrite</Event><Handler>CommonModule.OrderService.OnOrderWrite</Handler>\
         </Properties></EventSubscription></MetaDataObject>",
    ),
    (
        RIGHTS,
        "<Rights><object><name>Document.SalesOrder</name><right><name>Read</name>\
         <value>true</value></right></object></Rights>",
    ),
    (
        "CommonTemplates/Sales.xml",
        "<MetaDataObject><CommonTemplate uuid=\"sales\"><Properties><Name>Sales</Name>\
         <TemplateType>DataCompositionSchema</TemplateType></Properties></CommonTemplate>\
         </MetaDataObject>",
    ),
    (
        "CommonTemplates/Sales/Ext/Template.xml",
        "<DataCompositionSchema xmlns=\"http://v8.1c.ru/8.1/data-composition-system/schema\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dataSet xsi:type=\"DataSetQuery\">\
         <name>Orders</name><query>ВЫБРАТЬ Ссылка ИЗ Документ.SalesOrder</query></dataSet>\
         </DataCompositionSchema>",
    ),
    ("README.md", "# Пример\n"),
    ("tools/build.py", "def build():\n    pass\n"),
];
