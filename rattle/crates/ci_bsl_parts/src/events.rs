//! Русские имена событий. В выгрузке они записаны английскими
//! идентификаторами платформы, а таблицы хранят имена из Конфигуратора.

/// События форм и их элементов (`form_event_to_russian`).
const FORM_EVENTS: [(&str, &str); 92] = [
    ("OnOpen", "ПриОткрытии"),
    ("OnClose", "ПриЗакрытии"),
    ("BeforeClose", "ПередЗакрытием"),
    ("OnCreateAtServer", "ПриСозданииНаСервере"),
    ("OnReadAtServer", "ПриЧтенииНаСервере"),
    ("BeforeWrite", "ПередЗаписью"),
    ("BeforeWriteAtServer", "ПередЗаписьюНаСервере"),
    ("OnWriteAtServer", "ПриЗаписиНаСервере"),
    ("AfterWrite", "ПослеЗаписи"),
    ("AfterWriteAtServer", "ПослеЗаписиНаСервере"),
    (
        "FillCheckProcessingAtServer",
        "ОбработкаПроверкиЗаполненияНаСервере",
    ),
    ("NotificationProcessing", "ОбработкаОповещения"),
    ("ChoiceProcessing", "ОбработкаВыбора"),
    ("NewWriteProcessing", "ОбработкаЗаписиНового"),
    ("OnReopen", "ПриПовторномОткрытии"),
    ("ExternalEvent", "ВнешнееСобытие"),
    ("URLProcessing", "ОбработкаНавигационнойСсылки"),
    (
        "OnSaveDataInSettingsAtServer",
        "ПриСохраненииДанныхВНастройкахНаСервере",
    ),
    (
        "OnLoadDataFromSettingsAtServer",
        "ПриЗагрузкеДанныхИзНастроекНаСервере",
    ),
    (
        "BeforeLoadDataFromSettingsAtServer",
        "ПередЗагрузкойДанныхИзНастроекНаСервере",
    ),
    ("OnChange", "ПриИзменении"),
    ("StartChoice", "НачалоВыбора"),
    ("StartListChoice", "НачалоВыбораИзСписка"),
    ("Clearing", "Очистка"),
    ("Opening", "Открытие"),
    ("AutoComplete", "АвтоПодбор"),
    ("TextEditEnd", "ОкончаниеВводаТекста"),
    ("EditTextChange", "ИзменениеТекстаРедактирования"),
    ("Click", "Нажатие"),
    ("Selection", "Выбор"),
    ("ValueChoice", "ВыборЗначения"),
    ("BeforeAddRow", "ПередНачаломДобавления"),
    ("BeforeRowChange", "ПередНачаломИзменения"),
    ("BeforeDeleteRow", "ПередУдалением"),
    ("AfterDeleteRow", "ПослеУдаления"),
    ("OnStartEdit", "ПриНачалеРедактирования"),
    ("OnEditEnd", "ПриОкончанииРедактирования"),
    ("BeforeEditEnd", "ПередОкончаниемРедактирования"),
    ("OnActivateRow", "ПриАктивизацииСтроки"),
    ("OnActivateCell", "ПриАктивизацииЯчейки"),
    ("OnActivateField", "ПриАктивизацииПоля"),
    ("OnActivate", "ПриАктивизации"),
    ("Drag", "Перетаскивание"),
    ("DragStart", "НачалоПеретаскивания"),
    ("DragEnd", "ОкончаниеПеретаскивания"),
    ("DragCheck", "ПроверкаПеретаскивания"),
    ("BeforeExpand", "ПередРазворачиванием"),
    ("BeforeCollapse", "ПередСворачиванием"),
    ("OnCurrentPageChange", "ПриСменеСтраницы"),
    ("OnGetDataAtServer", "ПриПолученииДанныхНаСервере"),
    ("DetailProcessing", "ОбработкаРасшифровки"),
    (
        "AdditionalDetailProcessing",
        "ОбработкаДополнительнойРасшифровки",
    ),
    ("DocumentComplete", "ДокументСформирован"),
    ("OnClick", "ПриНажатии"),
    ("Creating", "Создание"),
    (
        "OnUpdateUserSettingSetAtServer",
        "ПриОбновленииСоставаПользовательскихНастроекНаСервере",
    ),
    (
        "OnSaveUserSettingsAtServer",
        "ПриСохраненииПользовательскихНастроекНаСервере",
    ),
    (
        "OnLoadUserSettingsAtServer",
        "ПриЗагрузкеПользовательскихНастроекНаСервере",
    ),
    (
        "BeforeLoadUserSettingsAtServer",
        "ПередЗагрузкойПользовательскихНастроекНаСервере",
    ),
    ("OnSaveVariantAtServer", "ПриСохраненииВариантаНаСервере"),
    ("OnLoadVariantAtServer", "ПриЗагрузкеВариантаНаСервере"),
    (
        "BeforeLoadVariantAtServer",
        "ПередЗагрузкойВариантаНаСервере",
    ),
    ("BeforePrint", "ПередПечатью"),
    ("Tuning", "Регулирование"),
    ("RefreshRequestProcessing", "ОбработкаЗапросаОбновления"),
    ("URLGetProcessing", "ОбработкаПолученияНавигационнойСсылки"),
    (
        "URLListGetProcessing",
        "ОбработкаПолученияСпискаНавигационныхСсылок",
    ),
    ("NavigationProcessing", "ОбработкаПерехода"),
    ("ActivationProcessing", "ОбработкаАктивизации"),
    ("OnChangeAreaContent", "ПриИзмененииСодержимогоОбласти"),
    ("OnPeriodOutput", "ПриВыводеПериода"),
    ("OnIntervalEditEnd", "ПриОкончанииРедактированияИнтервала"),
    ("OnActivateDate", "ПриАктивизацииДаты"),
    ("OnCurrentParentChange", "ПриСменеТекущегоРодителя"),
    (
        "OnCurrentRepresentationPeriodChange",
        "ПриСменеТекущегоПериодаОтображения",
    ),
    ("MultipleValueOpening", "ОткрытиеМножественногоЗначения"),
    ("MultipleValuesDelete", "УдалениеМножественныхЗначений"),
    ("BeforeStartEdit", "ПередНачаломРедактирования"),
    ("BeforeStartQuickEdit", "ПередНачаломБыстрогоРедактирования"),
    ("BeforeCreate", "ПередСозданием"),
    ("BeforeDelete", "ПередУдалением"),
    ("BeforeExecute", "ПередВыполнением"),
    ("CommandGenerateProcessing", "ОбработкаФормированияКоманд"),
    (
        "OnMainServerAvailabilityChange",
        "ПриИзмененииДоступностиОсновногоСервера",
    ),
    (
        "OnClientApplicationSuspend",
        "ПриЗасыпанииКлиентскогоПриложения",
    ),
    (
        "OnClientApplicationResume",
        "ПриПробужденииКлиентскогоПриложения",
    ),
    ("OnReopenFromOtherServer", "ПриПереоткрытииСДругогоСервера"),
    (
        "BeforeReopenFromOtherServer",
        "ПередПереоткрытиемСДругогоСервера",
    ),
    (
        "AddInDetachmentOnError",
        "ОтключениеВнешнейКомпонентыПриОшибке",
    ),
    ("OnChangeDisplaySettings", "ПриИзмененииПараметровЭкрана"),
    (
        "CollaborationSystemUsersAutoComplete",
        "АвтоПодборПользователейСистемыВзаимодействия",
    ),
    (
        "CollaborationSystemUsersChoiceFormGetProcessing",
        "ОбработкаПолученияФормыВыбораПользователейСистемыВзаимодействия",
    ),
];

/// События подписок (`EVENT_NAMES`). От событий форм отличаются.
const SUBSCRIPTION_EVENTS: [(&str, &str); 22] = [
    ("BeforeWrite", "ПередЗаписью"),
    ("OnWrite", "ПриЗаписи"),
    ("AfterWrite", "ПослеЗаписи"),
    ("BeforeDelete", "ПередУдалением"),
    ("OnCopy", "ПриКопировании"),
    ("Filling", "ОбработкаЗаполнения"),
    ("FillCheckProcessing", "ОбработкаПроверкиЗаполнения"),
    ("Posting", "ОбработкаПроведения"),
    ("UndoPosting", "ОбработкаУдаленияПроведения"),
    ("OnSetNewNumber", "ПриУстановкеНовогоНомера"),
    ("OnSetNewCode", "ПриУстановкеНовогоКода"),
    ("FormGetProcessing", "ОбработкаПолученияФормы"),
    (
        "PresentationGetProcessing",
        "ОбработкаПолученияПредставления",
    ),
    (
        "PresentationFieldsGetProcessing",
        "ОбработкаПолученияПолейПредставления",
    ),
    ("OnSendDataToMaster", "ПриОтправкеДанныхГлавному"),
    ("OnSendDataToSlave", "ПриОтправкеДанныхПодчиненному"),
    ("OnSendNodeDataToSlave", "ПриОтправкеДанныхУзлаПодчиненному"),
    ("OnReceiveDataFromMaster", "ПриПолученииДанныхОтГлавного"),
    ("OnReceiveDataFromSlave", "ПриПолученииДанныхОтПодчиненного"),
    ("BeforeDeleteAtServer", "ПередУдалениемНаСервере"),
    ("ChoiceDataGetProcessing", "ОбработкаПолученияДанныхВыбора"),
    ("OnCopyAtServer", "ПриКопированииНаСервере"),
];

fn find(names: &[(&'static str, &'static str)], event: &str) -> Option<&'static str> {
    for (english, russian) in names {
        if *english == event {
            return Some(*russian);
        }
    }
    None
}

/// Неизвестное имя возвращается как есть.
pub fn form_event_to_russian(event: &str) -> &str {
    find(&FORM_EVENTS, event).unwrap_or(event)
}

/// Неизвестное имя возвращается как есть.
pub fn event_to_russian(event: &str) -> &str {
    find(&SUBSCRIPTION_EVENTS, event).unwrap_or(event)
}
