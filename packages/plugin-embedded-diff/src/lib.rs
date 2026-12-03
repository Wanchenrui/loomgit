#![no_std]

extern crate alloc;
use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use roxmltree::Node;
use serde_json::Value;

#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

type Row = (String, String, String);

fn ioc_group(key: &str) -> &str {
    let domain = key.split('.').next().unwrap_or(key);
    if (domain.starts_with('P') && domain.as_bytes().get(2).is_some_and(u8::is_ascii_digit))
        || domain == "GPIO"
        || key.starts_with("Mcu.Pin")
    {
        "Pinout & GPIO"
    } else if domain == "RCC" {
        "RCC 时钟树"
    } else if domain == "ProjectManager" {
        "ProjectManager 工程属性"
    } else if [
        "FREERTOS",
        "FreeRTOS",
        "LWIP",
        "USB_DEVICE",
        "FATFS",
        "MBEDTLS",
        "THREADX",
    ]
    .iter()
    .any(|prefix| domain.starts_with(prefix))
    {
        "中间件"
    } else if [
        "USART", "UART", "SPI", "I2C", "ADC", "TIM", "DMA", "NVIC", "CAN", "FDCAN",
    ]
    .iter()
    .any(|prefix| domain.starts_with(prefix))
    {
        domain
    } else {
        "工程配置"
    }
}

fn ioc(text: &str) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', '!']) {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or("工程参数缺少等号")?;
        let key = key.trim();
        rows.push((ioc_group(key).into(), key.into(), value.trim().into()));
    }
    Ok(rows)
}

fn segment(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('[', "%5B")
        .replace(']', "%5D")
}

fn identity<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let tag = node.tag_name().name();
    let attrs = match tag {
        "listOptionValue" => &["value"][..],
        "configuration" | "tool" | "option" => &["name", "superClass", "id"],
        _ => &["name", "id", "key", "moduleId", "path", "code", "symbol"],
    };
    attrs
        .iter()
        .find_map(|attr| node.attribute(*attr))
        .or_else(|| {
            // Keil stores target, file and group names as child elements.
            ["TargetName", "GroupName", "FilePath", "FileName", "name"]
                .iter()
                .find_map(|name| {
                    node.children()
                        .find(|child| child.has_tag_name(*name))
                        .and_then(|child| child.text())
                })
        })
}

fn xml_group<'a>(node: Node<'a, '_>, inherited: &'a str) -> &'a str {
    let ty = node.attribute("valueType").unwrap_or("");
    match ty {
        "definedSymbols" | "undefDefinedSymbols" => return "预处理宏 (-D)",
        "includePath" | "includeFiles" => return "头文件目录 (-I)",
        _ => {}
    }
    let tag = node.tag_name().name().to_ascii_lowercase();
    let class = node
        .attribute("superClass")
        .unwrap_or("")
        .to_ascii_lowercase();
    if tag == "define" || class.contains("definedsymbols") || class.contains("preprocessor.def") {
        "预处理宏 (-D)"
    } else if tag == "includepath" || class.contains("include.path") {
        "头文件目录 (-I)"
    } else if tag.contains("clock") {
        "时钟"
    } else if tag.contains("pin") {
        "引脚"
    } else if tag.contains("component") {
        "组件"
    } else if class.contains("optim") {
        "编译优化"
    } else if class.contains("linker") || tag == "scatterfile" {
        "链接"
    } else {
        inherited
    }
}

fn element(
    node: Node<'_, '_>,
    parent: &str,
    group: &str,
    depth: usize,
    rows: &mut Vec<Row>,
) -> Result<(), String> {
    if depth > 96 {
        return Err("XML 嵌套过深".into());
    }
    let tag = node.tag_name();
    let namespace = tag
        .namespace()
        .map(|s| format!("{{{}}}", segment(s)))
        .unwrap_or_default();
    let mut path = format!("{parent}/{namespace}{}", tag.name());
    if let Some(id) = identity(node) {
        path.push_str(&format!("[{}]", segment(id)));
    }
    let group = xml_group(node, group);
    let mut attrs: Vec<_> = node
        .attributes()
        .map(|a| (a.namespace().unwrap_or(""), a.name(), a.value()))
        .collect();
    attrs.sort_unstable();
    let mut parts: Vec<String> = attrs
        .iter()
        .map(|(ns, k, v)| {
            if ns.is_empty() {
                format!("{k}={v:?}")
            } else {
                format!("{{{ns}}}{k}={v:?}")
            }
        })
        .collect();
    let text = node
        .children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect::<String>();
    let text = text.trim();
    if !text.is_empty() {
        // These IDE fields encode sets in a single element.
        let separator = match tag.name() {
            "Define" => Some(','),
            "IncludePath" => Some(';'),
            _ => None,
        };
        if let Some(sep) = separator {
            for value in text.split(sep).map(str::trim).filter(|s| !s.is_empty()) {
                rows.push((
                    group.into(),
                    format!("{path}/[{}]", segment(value)),
                    value.into(),
                ));
            }
        } else {
            parts.push(format!("{text:?}"));
        }
    }
    if !parts.is_empty() || (text.is_empty() && !node.children().any(|n| n.is_element())) {
        rows.push((group.into(), path.clone(), parts.join(" ")));
    }
    for child in node.children().filter(Node::is_element) {
        element(child, &path, group, depth + 1, rows)?;
    }
    Ok(())
}

fn normalize(input: &[u8]) -> Result<Vec<Row>, String> {
    let input: Value = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    let path = input["path"].as_str().ok_or("缺少文件名")?;
    let text = input["text"]
        .as_str()
        .ok_or("缺少文本")?
        .trim_start_matches('\u{feff}');
    if text.is_empty() || path.to_ascii_lowercase().ends_with(".ioc") {
        return ioc(text);
    }
    let options = roxmltree::ParsingOptions {
        nodes_limit: 65_536,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    element(doc.root_element(), "", "工程配置", 0, &mut rows)?;
    Ok(rows)
}

// A fresh store owns each invocation and drops both buffers when it returns.
#[no_mangle]
pub extern "C" fn alloc(len: u32) -> *mut u8 {
    Box::into_raw(vec![0; len as usize].into_boxed_slice()) as *mut u8
}

#[no_mangle]
pub unsafe extern "C" fn normalize_diff(ptr: *const u8, len: u32) -> u64 {
    let input = unsafe { core::slice::from_raw_parts(ptr, len as usize) };
    let value = match normalize(input) {
        Ok(rows) => serde_json::to_vec(&rows),
        Err(error) => serde_json::to_vec(&serde_json::json!({"error": error})),
    }
    .unwrap();
    let len = value.len() as u64;
    let address = Box::into_raw(value.into_boxed_slice()) as *mut u8 as u32;
    (u64::from(address) << 32) | len
}
