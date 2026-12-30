#!/usr/bin/env python3
"""externals.py ПАПКА — выгрузка с внешними обработками, обычными формами, подписями по языкам и
строковыми обращениями; рядом, в ПАПКА-edt, — проект EDT. На них сверяются ../ci_bsl/compare.py и
add_cases.py."""
import sys,os,shutil,struct
R=sys.argv[1]; shutil.rmtree(R,ignore_errors=True)
def w(p,b):
    p=os.path.join(R,p); os.makedirs(os.path.dirname(p),exist_ok=True)
    open(p,'wb').write(b if isinstance(b,bytes) else b.encode())
NS='xmlns="http://v8.1c.ru/8.3/MDClasses" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:v8="http://v8.1c.ru/8.1/data/core"'
n=[0]
def syn(d): return '<Synonym>'+''.join(f'<v8:item><v8:lang>{l}</v8:lang><v8:content>{t}</v8:content></v8:item>' for l,t in d)+'</Synonym>'
def obj(k,name,props='',ch=''):
    n[0]+=1
    return f'<MetaDataObject {NS}><{k} uuid="00000000-0000-4000-8000-{n[0]:012x}"><Properties><Name>{name}</Name>{props}</Properties><ChildObjects>{ch}</ChildObjects></{k}></MetaDataObject>'
def attr(name,t,s=''): return f'<Attribute uuid="a"><Properties><Name>{name}</Name>{s}<Type><v8:Type>{t}</v8:Type></Type></Properties></Attribute>'
def ts(name,s,ch): return f'<TabularSection uuid="t"><Properties><Name>{name}</Name>{s}<StandardAttributes><StandardAttribute name="LineNumber">{syn([("ru","Номер")])}</StandardAttribute></StandardAttributes></Properties><ChildObjects>{ch}</ChildObjects></TabularSection>'
def formxml(evs,items=''): return '<Form xmlns="http://v8.1c.ru/8.3/xcf/logform"><Events>'+''.join(f'<Event name="{e}">{h}</Event>' for e,h in evs)+f'</Events>{items}</Form>'
def block(d,room):
    return (b'\r\n%08x %08x 7fffffff \r\n'%(len(d),room)+d).ljust(31+room,b'\0')
def formbin(layout,module):
    c=b'';b=b''
    for name,t in (('form',layout),('module',module)):
        h=bytes(20)+name.encode('utf-16-le')+bytes(4)
        for d in (h,t.encode()):
            c+=struct.pack('<I',16+31+512+len(b)); b+=block(d,len(d))
        c+=struct.pack('<I',0x7fffffff)
    return bytes([0xff,0xff,0xff,0x7f,0,2,0,0,0,0,0,0,0,0,0,0])+block(c,512)+b
E='e1692cc2-605b-4535-84dd-28440238746c'
def layout(*ev): return '{27,\r\n{'+''.join(f'{{{c},{E},\r\n{{3,"{h}",{{1,"{h}",{{1,1,{{"ru","х"}}}}}}}}}}' for c,h in ev)+'}}'
DCS='<DataCompositionSchema xmlns="http://v8.1c.ru/8.1/data-composition-system/schema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dataSource><name>И1</name><dataSourceType>Local</dataSourceType></dataSource><dataSet xsi:type="DataSetQuery"><name>Набор1</name><dataSource>И1</dataSource><query>%s</query></dataSet></DataCompositionSchema>'
q=lambda t: DCS%f'ВЫБРАТЬ Т.Ссылка ИЗ {t} КАК Т'
B='base/'
def cfg(name,ch): return obj('Configuration',name,'',ch)
w(B+'Configuration.xml',cfg('Конф','<Catalog>Товары</Catalog><Catalog>Цены</Catalog><Document>Заказ</Document><DataProcessor>Чистка</DataProcessor><CommonModule>Общий</CommonModule><CommonModule>ОбщегоНазначения</CommonModule><CommonForm>Общая</CommonForm><CommonForm>Управляемая</CommonForm><CommonTemplate>Схема</CommonTemplate><CommonTemplate>Две</CommonTemplate><Report>Продажи</Report><Subsystem>Склад</Subsystem>'))
w(B+'Catalogs/Товары.xml',obj('Catalog','Товары',syn([('en','Goods'),('ru','Товары мои')]),attr('Вид','cfg:CatalogRef.Цены',syn([('en','Kind'),('ru','Вид т')]))+ts('Цены',syn([('en','Prices'),('ru','Цены т')]),attr('Цена','xs:decimal',syn([('ru','Ц')])))+ts('Пусто','<Synonym/>',attr('А','cfg:CatalogRef.Цены'))+ts('Англ',syn([('en','Eng'),('de','Deu')]),'')+'<Form>Список</Form><Form>Старая</Form><Form>Битая</Form><Template>Две</Template>'))
w(B+'Catalogs/Цены.xml',obj('Catalog','Цены'))
w(B+'Documents/Заказ.xml',obj('Document','Заказ',syn([('ru','Заказ клиента')]),attr('Т','cfg:CatalogRef.Товары')))
w(B+'Documents/Заказ/Ext/ObjectModule.bsl','\ufeff// Проводит заказ\r\nПроцедура ОбработкаПроведения(Отказ)\r\n\tОбщий.Записать();\r\n\tОткрытьФорму("Справочник.Товары.Форма.Старая");\r\n\tС = "e1cib/list/Справочник.Товары";\r\n\tС = "E1cib/data/Документ.Заказ?ref=1";\r\n\tТип("{http://v8.1c.ru/8.1/data/enterprise/current-config}CatalogRef.Товары");\r\n\tТ = "{http://x}Справочник.Товары";\r\n\tТ = "{http://x}Справочник.Товары КАК Т";\r\n\tТ = "{x}СправочникСсылка.Товары";\r\n\tМ = ОбщегоНазначения.ОбщийМодуль(\r\n\t\t// пояснение\r\n\r\n\t\t"Общий"\r\n\t\t);\r\n\tМ.Записать();\r\n\tМ = ОбщегоНазначения.ОбщийМодуль("Общий"\r\n\t);\r\n\tМ = ОбщийМодуль(\r\n\t"Справочники.Товары").Х();\r\n\tМ = ОбщийМодуль(\r\n\tИмя);\r\n\tМ = ОбщийМодуль("А"\r\n\t+ "Б");\r\n\tЗ = "ВЫБРАТЬ 1 ИЗ Справочник.Товары\r\n\t|e1cib/ Справочник.Цены";\r\nКонецПроцедуры\r\n')
w(B+'CommonModules/Общий.xml',obj('CommonModule','Общий','<Server>true</Server>'))
w(B+'CommonModules/Общий/Ext/Module.bsl','\ufeffПроцедура Записать() Экспорт\nКонецПроцедуры\n\n#Если Сервер Тогда\nПроцедура Повтор() Экспорт\nКонецПроцедуры\n#Иначе\nПроцедура Повтор() Экспорт\nКонецПроцедуры\n#КонецЕсли\n')
w(B+'CommonModules/ОбщегоНазначения.xml',obj('CommonModule','ОбщегоНазначения','<Server>true</Server>'))
w(B+'CommonModules/ОбщегоНазначения/Ext/Module.bsl','Функция ОбщийМодуль(Имя) Экспорт\n\tВозврат Вычислить(Имя);\nКонецФункции\n')
ordn='<FormType>Ordinary</FormType>'
def ordinary(d,name,lay,mod,x=True):
    if x: w(d+f'{name}.xml',obj('Form' if 'Forms/' in d and 'CommonForms' not in d else 'CommonForm',name,ordn))
    w(d+f'{name}/Ext/Form.bin',formbin(lay,mod))
MOD='\ufeff// Форма списка\r\nПроцедура ПриОткрытии()\r\n\tОбщий.Записать();\r\n\tПомощник();\r\n\tЭтотОбъект.Заполнить();\r\nКонецПроцедуры\r\n\r\nПроцедура Помощник()\r\n\tЗ = "Документ.Заказ";\r\nКонецПроцедуры\r\n\r\nПроцедура КнопкаНажатие(Элемент)\r\nКонецПроцедуры\r\n'
ordinary(B+'Catalogs/Товары/Forms/','Старая',layout(('70001','ПриОткрытии'),('70003','ПриЗакрытии'),('1','КнопкаНажатие'),('80001','помощник'),('x1','Нет'),('5','с пробелом')),MOD)
w(B+'Catalogs/Товары/Forms/Битая.xml',obj('Form','Битая',ordn)); w(B+'Catalogs/Товары/Forms/Битая/Ext/Form.bin',b'\xff\xff\xff\x7f garbage')
w(B+'Catalogs/Товары/Forms/Список.xml',obj('Form','Список')); w(B+'Catalogs/Товары/Forms/Список/Ext/Form.xml',formxml([('OnOpen','ПриОткрытии')])); w(B+'Catalogs/Товары/Forms/Список/Ext/Form/Module.bsl','Процедура ПриОткрытии(Отказ)\nКонецПроцедуры\n')
w(B+'Catalogs/Товары/Ext/ObjectModule.bsl','Процедура Заполнить() Экспорт\nКонецПроцедуры\n')
w(B+'Catalogs/Товары/Templates/Две.xml',obj('Template','Две','<TemplateType>DataCompositionSchema</TemplateType>')); w(B+'Catalogs/Товары/Templates/Две/Ext/Template.bin',b'\0\1'); w(B+'Catalogs/Товары/Templates/Две/Ext/Template.xml',q('Документ.Заказ'))
ordinary(B+'CommonForms/','Общая',layout(('70000','ПередОткрытием'),('70001','ПриОткрытии')),MOD)
w(B+'CommonForms/Управляемая.xml',obj('CommonForm','Управляемая')); w(B+'CommonForms/Управляемая/Ext/Form.xml',formxml([('OnOpen','ПриОткрытии')])); w(B+'CommonForms/Управляемая/Ext/Form/Module.bsl','Процедура ПриОткрытии(Отказ)\nКонецПроцедуры\n')
w(B+'CommonTemplates/Схема.xml',obj('CommonTemplate','Схема','<TemplateType>DataCompositionSchema</TemplateType>')); w(B+'CommonTemplates/Схема/Ext/Template.xml',q('Справочник.Товары'))
w(B+'CommonTemplates/Две.xml',obj('CommonTemplate','Две','<TemplateType>DataCompositionSchema</TemplateType>')); w(B+'CommonTemplates/Две/Ext/Template.bin',b'\0\1'); w(B+'CommonTemplates/Две/Ext/Template.xml',q('Справочник.Цены'))
w(B+'Reports/Продажи.xml',obj('Report','Продажи')); w(B+'DataProcessors/Чистка.xml',obj('DataProcessor','Чистка','',attr('Г','cfg:CatalogRef.Цены')))
w(B+'Subsystems/Склад.xml',obj('Subsystem','Склад',syn([('ru','Склад')])+'<Content><xr:Item xmlns:xr="http://v8.1c.ru/8.3/xcf/readable">Catalog.Товары</xr:Item></Content>'))
w(B+'Subsystems/НеВСоставе.xml',obj('Subsystem','НеВСоставе'))
# глубокая схема
deep='<DataCompositionSchema xmlns="http://v8.1c.ru/8.1/data-composition-system/schema">'+'<a>'*600+'</a>'*600+'</DataCompositionSchema>'
# внешние: выгрузка Конфигуратора
M='Процедура Открыть(Отказ)\n\tСчитать();\nКонецПроцедуры\nПроцедура Считать() Экспорт\n\tОбщий.Записать();\nКонецПроцедуры\n'
def ext(d,kind,name,ref,forms=(),tpl=None):
    ch=attr('Грядка',f'cfg:CatalogRef.{ref}',syn([('ru','Гр')]))+''.join(f'<Form>{f}</Form>' for f in forms)+(f'<Template>{tpl}</Template>' if tpl else '')+ts('Строки',syn([('en','R'),('ru','Стр')]),attr('Х','cfg:DocumentRef.Заказ'))
    w(f'{d}/{name}.xml',obj(kind,name,syn([('ru',f'Внешний {name}')]),ch))
    w(f'{d}/{name}/Ext/ObjectModule.bsl','// Считает\nПроцедура Считать() Экспорт\n\tОбщий.Записать();\nКонецПроцедуры\n')
    for f in forms:
        w(f'{d}/{name}/Forms/{f}.xml',obj('Form',f)); 
        if f=='Обычная': w(f'{d}/{name}/Forms/{f}/Ext/Form.bin',formbin(layout(('70001','ПриОткрытии')),MOD))
        else: w(f'{d}/{name}/Forms/{f}/Ext/Form.xml',formxml([('OnOpen','Открыть')])); w(f'{d}/{name}/Forms/{f}/Ext/Form/Module.bsl',M)
    if tpl: w(f'{d}/{name}/Templates/{tpl}.xml',obj('Template',tpl,'<TemplateType>DataCompositionSchema</TemplateType>')); w(f'{d}/{name}/Templates/{tpl}/Ext/Template.xml',q('Справочник.Товары'))
ext('external','ExternalReport','Влажность','Товары',('Форма','Обычная'),'Схема')
ext('external','ExternalDataProcessor','Полив','Цены',('Форма',))
ext('external2','ExternalReport','Продажи','Товары',('Форма',),'Схема')
ext('ещё/раз','ExternalReport','Урожай','Товары',('Форма',)); ext('ещё/два','ExternalReport','Урожай','Цены',('Форма','Вторая'),'Схема')
def unpacked(d,marker,folder,kind,name,forms=('Форма',)):
    w(f'{d}/Configuration.xml',cfg(name,'')); w(f'{d}/{marker}.json','{}')
    w(f'{d}/{marker}.obj.bsl','Процедура Открыть() Экспорт\n\tОбщий.Записать();\nКонецПроцедуры\n')
    w(f'{d}/{folder}/{name}/{name}.xml',obj(kind,name,'',attr('Склад','cfg:CatalogRef.Товары')+''.join(f'<Form>{f}</Form>' for f in forms)))
    for f in forms:
        w(f'{d}/{folder}/{name}/Forms/{f}/Ext/Form.xml',formxml([('OnOpen','Открыть')])); w(f'{d}/{folder}/{name}/Forms/{f}/Ext/Form/Module.bsl',M)
unpacked('epf/Чистка базы','ExternalDataProcessor','DataProcessors','DataProcessor','Чистка')
unpacked('epf/Чистка 2','ExternalDataProcessor','DataProcessors','DataProcessor','Чистка',('Форма','Другая'))
unpacked('erf/Отчёт','ExternalReport','Reports','Report','Остатки')
# глубоко вложенная схема
w('external/Глубокий.xml',obj('ExternalReport','Глубокий','','<Template>С</Template>')); w('external/Глубокий/Templates/С.xml',obj('Template','С','<TemplateType>DataCompositionSchema</TemplateType>')); w('external/Глубокий/Templates/С/Ext/Template.xml',deep)
# EDT
R+='-edt'; shutil.rmtree(R,ignore_errors=True)
D='xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" xmlns:core="http://g5.1c.ru/v8/dt/mcore"'
def mdo(k,name,body=''): n[0]+=1; return f'<?xml version="1.0" encoding="UTF-8"?>\n<mdclass:{k} {D} uuid="00000000-0000-4000-9000-{n[0]:012x}">\n<name>{name}</name>\n{body}\n</mdclass:{k}>\n'
def es(*x): return ''.join(f'<synonym><key>{l}</key><value>{t}</value></synonym>' for l,t in x)
S='edt/src/'
w(S+'Configuration/Configuration.mdo',mdo('Configuration','ЕДТ','<commonModules>CommonModule.Модуль</commonModules><catalogs>Catalog.Склады</catalogs><eventSubscriptions>EventSubscription.ПередЗаписью</eventSubscriptions>'))
w(S+'CommonModules/Модуль/Модуль.mdo',mdo('CommonModule','Модуль','<server>true</server>')); w(S+'CommonModules/Модуль/Module.bsl','Процедура ПередЗаписьюСклада(Источник, Отказ) Экспорт\nКонецПроцедуры\n')
w(S+'Catalogs/Склады/Склады.mdo',mdo('Catalog','Склады',es(('en','Stores'),('ru','Склады м'))+'<attributes uuid="1"><name>Р</name>'+es(('en','A'),('ru','Р м'))+'<type><types>CatalogRef.Склады</types></type></attributes><tabularSections uuid="2"><name>Ячейки</name>'+es(('en','Cells'),('ru','Ячейки м'))+'<attributes uuid="3"><name>Код</name>'+es(('de','D'),('en','C'))+'<type><types>String</types></type></attributes></tabularSections><tabularSections uuid="4"><name>Англ</name>'+es(('en','E'),('de','D'))+'</tabularSections><forms uuid="5"><name>Форма</name></forms><templates uuid="6"><name>Макет</name>'+es(('en','T'),('ru','Макет м'))+'<templateType>DataCompositionSchema</templateType></templates>'))
w(S+'Catalogs/Склады/Templates/Макет/Template.dcs',q('Справочник.Склады'))
w(S+'Catalogs/Склады/Forms/Форма/Form.form','<?xml version="1.0" encoding="UTF-8"?>\n<form:Form xmlns:form="http://g5.1c.ru/v8/dt/form"><handlers><event>OnOpen</event><name>ПриОткрытии</name></handlers></form:Form>\n'); w(S+'Catalogs/Склады/Forms/Форма/Module.bsl','Процедура ПриОткрытии()\nКонецПроцедуры\n')
w(S+'EventSubscriptions/ПередЗаписью/ПередЗаписью.mdo',mdo('EventSubscription','ПередЗаписью','<source><types>CatalogObject.Склады</types><types>DefinedType.Тип</types></source><event>BeforeWrite</event><handler>CommonModule.Модуль.ПередЗаписьюСклада</handler>'))
