//! Проект EDT: связи объекта стоят подряд, состав раньше реквизитов, как у оригинала.

use common::Folder;

mod common;

fn attribute(name: &str, target: &str) -> String {
    format!(
        "<attributes><name>{name}</name><type><types>CatalogRef.{target}</types></type></attributes>"
    )
}

fn write(folder: &Folder, kind: &str, dir: &str, name: &str, body: &str) {
    let text = format!(
        "<?xml version=\"1.0\"?><mdclass:{kind} xmlns:mdclass=\"http://g5.1c.ru/v8/dt/metadata/mdclass\">\
         <name>{name}</name>{body}</mdclass:{kind}>"
    );
    folder.write(&format!("src/{dir}/{name}/{name}.mdo"), text.as_bytes());
}

#[test]
fn links_of_an_object_stand_together() {
    let folder = Folder::new();
    write(&folder, "Configuration", "", "Configuration", "");
    write(&folder, "Catalog", "Catalogs", "A", &attribute("Своя", "A"));
    write(
        &folder,
        "Catalog",
        "Catalogs",
        "B",
        &attribute("Чужая", "A"),
    );
    let content = "<content><mdObject>Catalog.B</mdObject></content>";
    let exchange = format!("{content}{}", attribute("Узел", "B"));
    write(&folder, "ExchangePlan", "ExchangePlans", "E", &exchange);
    write(
        &folder,
        "Subsystem",
        "Subsystems",
        "S",
        "<content>Catalog.A</content>",
    );
    write(&folder, "Task", "Tasks", "T", &attribute("Кому", "A"));
    let data = ci_bsl::build(&folder.index());
    let mut found = Vec::new();
    for link in &data.data_links {
        found.push(format!(
            "{} {} {}",
            link.from_object, link.link_kind, link.to_object
        ));
    }
    // Объекты одной папки идут от последнего к первому.
    let expected = [
        "Catalog.B attr Catalog.A",
        "Catalog.A attr Catalog.A",
        "ExchangePlan.E exchange_plan_content Catalog.B",
        "ExchangePlan.E attr Catalog.B",
        "Subsystem.S subsystem_content Catalog.A",
        "Task.T attr Catalog.A",
    ];
    assert_eq!(found, expected);
}
