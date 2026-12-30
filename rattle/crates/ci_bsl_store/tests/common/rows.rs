//! По строке в каждой таблице, все поля разные.

use ci_bsl_base::{
    BslData, CallGraphEdge, CodeUsage, ConfigManifest, DataLink, DcsDataset, DcsSchema,
    DirectEdgeFile, EventSubscription, ExportedProc, MetadataForm, MetadataModule, MetadataObject,
    MetadataParseIssue, ModuleVariableUser, Name, RoleRight, RoleRightsDetail, RoleRightsFlags,
    SubscriptionDefinedType,
};

/// Каждый вызов даёт новый текст.
struct Texts(usize);

impl Texts {
    fn text(&mut self) -> String {
        self.0 += 1;
        format!("ё{}", self.0)
    }

    fn name(&mut self) -> Name {
        self.text().into()
    }

    fn maybe(&mut self) -> Option<String> {
        Some(self.text())
    }
}

pub fn data() -> BslData {
    let mut t = Texts(0);
    let mut data = BslData::default();
    data.modules.push(MetadataModule {
        full_name: t.text(),
        object_name: t.text(),
        module_type: t.text(),
        object_id: t.text(),
        property_id: t.text(),
        config_version: t.maybe(),
        code_path: t.maybe(),
        extension_name: t.maybe(),
    });
    data.modules.push(MetadataModule::default());
    data.objects.push(MetadataObject {
        full_name: t.text(),
        meta_type: t.text(),
        name: t.text(),
        synonym: t.maybe(),
        attributes_json: Some(String::new()),
        synonyms_json: t.maybe(),
        sub_config: t.text(),
    });
    data.manifest.push(ConfigManifest {
        area: t.text(),
        full_name: t.text(),
        config_version: t.text(),
    });
    data.data_links.push(DataLink {
        from_object: t.text(),
        from_path: t.text(),
        to_object: t.text(),
        link_kind: t.text(),
        is_composite: true,
        is_universal: false,
        to_object_key: t.text(),
    });
    data.parse_issues.push(MetadataParseIssue {
        path: t.text(),
        layer: t.text(),
        owner: t.text(),
        message: "\0 \u{10FFFF}".to_string(),
    });
    data.forms.push(MetadataForm {
        owner_full_name: t.text(),
        form_name: t.text(),
        handlers_json: t.maybe(),
        source_paths_json: t.text(),
        parse_errors_json: t.maybe(),
    });
    data.subscriptions.push(EventSubscription {
        name: t.text(),
        event: t.text(),
        handler_module: t.text(),
        handler_proc: t.text(),
        sources_json: t.maybe(),
        owner: t.text(),
        source_path: t.text(),
        type_sets_json: t.text(),
        warnings_json: t.text(),
        adopted: true,
    });
    data.subscription_types.push(SubscriptionDefinedType {
        owner: t.text(),
        name: t.text(),
        types_json: t.text(),
    });
    data.role_rights.push(RoleRight {
        role_name: t.text(),
        object_name: t.text(),
        right_name: t.text(),
        object_name_key: t.text(),
    });
    data.role_flags.push(RoleRightsFlags {
        role_name: t.text(),
        set_for_new_objects: false,
        set_for_attributes_by_default: true,
        independent_rights_of_child_objects: false,
    });
    data.role_details.push(RoleRightsDetail {
        role_name: t.text(),
        object_name: t.text(),
        object_name_key: t.text(),
        right_name: t.text(),
        granted: true,
    });
    data.dcs_schemas.push(DcsSchema {
        template_full_name: t.text(),
        owner_full_name: t.text(),
        title: t.maybe(),
        content_file: t.maybe(),
        data_sets_json: t.maybe(),
        links_json: t.maybe(),
        calculated_fields_json: t.maybe(),
        totals_json: t.maybe(),
        parameters_json: t.maybe(),
        variants_json: t.maybe(),
        templates_count: 1,
        data_sets_count: 127,
        fields_count: 128,
        links_count: 16_384,
        calculated_fields_count: u32::MAX as usize,
        totals_count: 5,
        parameters_count: 6,
        variants_count: 7,
        nested_schemas_json: t.maybe(),
    });
    for parent in [None, Some(0), Some(1)] {
        data.dcs_datasets.push(DcsDataset {
            template_full_name: t.text(),
            data_set_name: t.text(),
            kind: t.text(),
            data_source: t.maybe(),
            object_name: None,
            query_text: t.maybe(),
            fields_json: t.maybe(),
            parent_set: t.text(),
            parent,
            nested_schema: t.text(),
        });
    }
    data.call_graph.push(CallGraphEdge {
        caller_proc_key: t.name(),
        callee_proc_name: t.name(),
        callee_proc_key: Some(t.name()),
        call_type: "direct".into(),
    });
    data.exported_procs.push(ExportedProc {
        path: t.name(),
        name: t.name(),
        kind: t.name(),
        owner: Some(t.name()),
        folder: None,
    });
    data.direct_edge_files.push(DirectEdgeFile {
        caller: t.name(),
        callee: t.name(),
        source_file: t.name(),
    });
    data.module_variable_users.push(ModuleVariableUser {
        file: t.name(),
        caller: t.name(),
        qualifier: t.name(),
        literal: t.name(),
        variable: t.name(),
    });
    data.code_usages.push(CodeUsage {
        object_ref: t.name(),
        object_ref_key: t.name(),
        member_path: Some(t.name()),
        usage_kind: t.name(),
        file_path: t.name(),
        line: 300,
    });
    data
}
