use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tablepro_core::debug::{DebugMember, DebugValue};

use super::class_info::{Field, LineTable, Method, Slot, ValueShape};
use super::connection::Connection;
use super::events::EventKind;
use super::packet::{IdKind, IdSizes, JdwpError, JdwpValue, Location, Reader, Writer};
use super::requests::{self, Command, StepDepth};
use crate::debugger::unit::Unit;

// A method's id is its own only within its class.
type MethodKey = (u64, u64);

#[derive(Default)]
struct Known {
    classes: HashMap<u64, Option<Unit>>,
    class_ids: HashMap<Unit, u64>,
    methods: HashMap<u64, Arc<Vec<Method>>>,
    line_tables: HashMap<MethodKey, Arc<LineTable>>,
    slots: HashMap<MethodKey, Arc<Vec<Slot>>>,
    fields: HashMap<u64, Arc<Vec<Field>>>,
}

pub(super) struct Frame {
    pub(super) id: u64,
    pub(super) location: Location,
}

// The server as a debugger sees it: a unit is the class `$Oracle/<kind>/<owner>/<name>`, a subprogram is a method, and
// a package's variables are its classes' static fields. What it answers about a class stays true, so it is asked once.
pub(super) struct VirtualMachine {
    connection: Connection,
    sizes: IdSizes,
    known: Mutex<Known>,
}

impl VirtualMachine {
    pub(super) async fn greet(connection: Connection) -> Result<Self, JdwpError> {
        let reply = connection.send(requests::ID_SIZES, &[]).await?;
        Ok(Self {
            sizes: IdSizes::read(&reply)?,
            connection,
            known: Mutex::default(),
        })
    }

    pub(super) fn sizes(&self) -> IdSizes {
        self.sizes
    }

    // Closed without a Dispose first, the server ends the session.
    pub(super) fn close(&self) {
        self.connection.close();
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn ask<T>(
        &self,
        command: Command,
        write: impl FnOnce(&mut Writer),
        read: impl FnOnce(Reader<'_>) -> Result<T, JdwpError>,
    ) -> Result<T, JdwpError> {
        let mut writer = Writer::new(self.sizes);
        write(&mut writer);
        let reply = self.connection.send(command, &writer.data).await?;
        read(Reader::new(&reply, self.sizes))
    }

    pub(super) async fn resume(&self) -> Result<(), JdwpError> {
        self.connection.send(requests::RESUME, &[]).await.map(drop)
    }

    async fn request_event(&self, request: Vec<u8>) -> Result<i32, JdwpError> {
        let reply = self.connection.send(requests::SET_EVENT, &request).await?;
        Reader::new(&reply, self.sizes).i32()
    }

    pub(super) async fn announce_class(&self, unit: &Unit) -> Result<(), JdwpError> {
        let request = requests::class_prepare(&unit.class_name(), self.sizes);
        self.connection.send(requests::SET_EVENT, &request).await.map(drop)
    }

    pub(super) async fn set_breakpoint(&self, at: Location) -> Result<i32, JdwpError> {
        self.request_event(requests::breakpoint(at, self.sizes)).await
    }

    pub(super) async fn set_step(&self, thread: u64, depth: StepDepth) -> Result<i32, JdwpError> {
        self.request_event(requests::step(thread, depth, self.sizes)).await
    }

    pub(super) async fn clear(&self, kind: EventKind, request: i32) -> Result<(), JdwpError> {
        let request = requests::clear(kind, request, self.sizes);
        self.connection.send(requests::CLEAR_EVENT, &request).await.map(drop)
    }

    pub(super) fn learn(&self, class: u64, signature: &str) -> Option<Unit> {
        let unit = Unit::from_class_signature(signature);
        let mut known = self.known();
        known.classes.insert(class, unit.clone());
        if let Some(unit) = &unit {
            known.class_ids.insert(unit.clone(), class);
        }
        unit
    }

    pub(super) async fn unit_of(&self, class: u64) -> Option<Unit> {
        if let Some(unit) = self.known().classes.get(&class) {
            return unit.clone();
        }
        let signature = self
            .ask(
                requests::SIGNATURE,
                |writer| writer.id(class, IdKind::ReferenceType),
                |mut reader| reader.string(),
            )
            .await
            .ok()?;
        self.learn(class, &signature)
    }

    pub(super) async fn loaded_class(&self, unit: &Unit) -> Option<u64> {
        if let Some(class) = self.known().class_ids.get(unit) {
            return Some(*class);
        }
        let signature = unit.class_signature();
        let class = self
            .ask(
                requests::CLASSES_BY_SIGNATURE,
                |writer| writer.string(&signature),
                |mut reader| {
                    let least = 1 + reader.sizes.reference_type + 4;
                    if reader.count(least)? == 0 {
                        return Ok(None);
                    }
                    let _type_tag = reader.u8()?;
                    reader.id(IdKind::ReferenceType).map(Some)
                },
            )
            .await
            .ok()??;
        self.learn(class, &signature);
        Some(class)
    }

    pub(super) async fn methods(&self, class: u64) -> Result<Arc<Vec<Method>>, JdwpError> {
        if let Some(methods) = self.known().methods.get(&class) {
            return Ok(methods.clone());
        }
        let ask = |writer: &mut Writer| writer.id(class, IdKind::ReferenceType);
        let methods = Arc::new(self.ask(requests::METHODS, ask, Method::read_list).await?);
        self.known().methods.insert(class, methods.clone());
        Ok(methods)
    }

    pub(super) async fn line_table(&self, class: u64, method: u64) -> Result<Arc<LineTable>, JdwpError> {
        if let Some(table) = self.known().line_tables.get(&(class, method)) {
            return Ok(table.clone());
        }
        let ask = |writer: &mut Writer| {
            writer.id(class, IdKind::ReferenceType);
            writer.id(method, IdKind::Method);
        };
        let table = Arc::new(self.ask(requests::LINE_TABLE, ask, LineTable::read).await?);
        self.known().line_tables.insert((class, method), table.clone());
        Ok(table)
    }

    pub(super) async fn slots(&self, class: u64, method: u64) -> Result<Arc<Vec<Slot>>, JdwpError> {
        if let Some(slots) = self.known().slots.get(&(class, method)) {
            return Ok(slots.clone());
        }
        let ask = |writer: &mut Writer| {
            writer.id(class, IdKind::ReferenceType);
            writer.id(method, IdKind::Method);
        };
        let slots = Arc::new(self.ask(requests::VARIABLE_TABLE, ask, Slot::read_table).await?);
        self.known().slots.insert((class, method), slots.clone());
        Ok(slots)
    }

    async fn fields(&self, class: u64) -> Result<Arc<Vec<Field>>, JdwpError> {
        if let Some(fields) = self.known().fields.get(&class) {
            return Ok(fields.clone());
        }
        let ask = |writer: &mut Writer| writer.id(class, IdKind::ReferenceType);
        let fields = Arc::new(self.ask(requests::FIELDS, ask, Field::read_list).await?);
        self.known().fields.insert(class, fields.clone());
        Ok(fields)
    }

    // Only a unit's own classes are asked for their lines. The line table of a local collection type's method ended the
    // target with ORA-00600 [kgamgub4_1] on 23.26.
    pub(super) async fn resolve(&self, location: Location) -> Option<(Unit, u32)> {
        let unit = self.unit_of(location.class).await?;
        let table = self.line_table(location.class, location.method).await.ok()?;
        Some((unit, table.line_at(location.index)?))
    }

    pub(super) async fn frames(&self, thread: u64) -> Result<Vec<Frame>, JdwpError> {
        let ask = |writer: &mut Writer| {
            writer.id(thread, IdKind::Object);
            writer.i32(0);
            writer.i32(-1);
        };
        self.ask(requests::FRAMES, ask, |mut reader| {
            let sizes = reader.sizes;
            let least = sizes.frame + 1 + sizes.reference_type + sizes.method + 8;
            (0..reader.count(least)?)
                .map(|_| {
                    Ok(Frame {
                        id: reader.id(IdKind::Frame)?,
                        location: reader.location()?,
                    })
                })
                .collect()
        })
        .await
    }

    // One slot that does not read fails the whole request. Each is then read alone, and only that one is None.
    pub(super) async fn frame_values(
        &self,
        thread: u64,
        frame: u64,
        slots: &[&Slot],
    ) -> Result<Vec<Option<JdwpValue>>, JdwpError> {
        match self.read_slots(thread, frame, slots).await {
            Err(JdwpError::Reply(_)) => {}
            read => return Ok(read?.into_iter().map(Some).collect()),
        }
        let mut values = Vec::with_capacity(slots.len());
        for slot in slots {
            let read = self.read_slots(thread, frame, std::slice::from_ref(slot)).await;
            values.push(read.ok().and_then(|read| read.first().copied()));
        }
        Ok(values)
    }

    async fn read_slots(&self, thread: u64, frame: u64, slots: &[&Slot]) -> Result<Vec<JdwpValue>, JdwpError> {
        if slots.is_empty() {
            return Ok(Vec::new());
        }
        let ask = |writer: &mut Writer| {
            writer.id(thread, IdKind::Object);
            writer.id(frame, IdKind::Frame);
            writer.count(slots.len());
            for slot in slots {
                writer.i32(slot.slot);
                writer.u8(slot.signature.bytes().next().unwrap_or(JdwpValue::OBJECT_TAG));
            }
        };
        let values = self.ask(requests::FRAME_VALUES, ask, read_values).await?;
        match values.len() == slots.len() {
            true => Ok(values),
            false => Err(JdwpError::Malformed),
        }
    }

    // The fields that hold a package's variables, with their values.
    pub(super) async fn static_values(&self, class: u64) -> Result<Vec<(Field, JdwpValue)>, JdwpError> {
        let statics: Vec<Field> = self
            .fields(class)
            .await?
            .iter()
            .filter(|field| field.is_static && !field.name.starts_with('_'))
            .cloned()
            .collect();
        if statics.is_empty() {
            return Ok(Vec::new());
        }
        let ask = |writer: &mut Writer| {
            writer.id(class, IdKind::ReferenceType);
            writer.count(statics.len());
            for field in &statics {
                writer.id(field.id, IdKind::Field);
            }
        };
        let values = self.ask(requests::STATIC_VALUES, ask, read_values).await?;
        Ok(statics.into_iter().zip(values).collect())
    }

    pub(super) async fn describe(&self, value: JdwpValue) -> DebugValue {
        let JdwpValue::Object(object) = value else {
            return DebugValue::Unreadable;
        };
        if object == 0 {
            return DebugValue::Text(None);
        }
        match self.shape(object).await {
            Ok(ValueShape::Scalar { value }) => match self.text(object, value).await {
                Ok(text) => DebugValue::Text(text),
                Err(_) => DebugValue::Unreadable,
            },
            Ok(ValueShape::Record { members }) => self
                .members(object, &members)
                .await
                .map_or(DebugValue::Unreadable, DebugValue::Record),
            Ok(ValueShape::Collection { values }) => {
                DebugValue::Collection(self.length(object, values).await.ok().flatten())
            }
            Ok(ValueShape::Opaque) | Err(_) => DebugValue::Unreadable,
        }
    }

    async fn shape(&self, object: u64) -> Result<ValueShape, JdwpError> {
        let class = self
            .ask(
                requests::OBJECT_TYPE,
                |writer| writer.id(object, IdKind::Object),
                |mut reader| {
                    let _type_tag = reader.u8()?;
                    reader.id(IdKind::ReferenceType)
                },
            )
            .await?;
        Ok(ValueShape::of(&self.fields(class).await?))
    }

    async fn field_values(&self, object: u64, fields: &[u64]) -> Result<Vec<JdwpValue>, JdwpError> {
        let ask = |writer: &mut Writer| {
            writer.id(object, IdKind::Object);
            writer.count(fields.len());
            for field in fields {
                writer.id(*field, IdKind::Field);
            }
        };
        self.ask(requests::OBJECT_VALUES, ask, read_values).await
    }

    async fn text(&self, object: u64, field: u64) -> Result<Option<String>, JdwpError> {
        match self.field_values(object, &[field]).await?.first() {
            Some(JdwpValue::Object(0)) => Ok(None),
            Some(JdwpValue::Object(text)) => self
                .ask(
                    requests::STRING_VALUE,
                    |writer| writer.id(*text, IdKind::Object),
                    |mut reader| reader.string(),
                )
                .await
                .map(Some),
            _ => Err(JdwpError::Malformed),
        }
    }

    // A record's own scalars. What nests deeper is left out.
    async fn members(&self, object: u64, members: &[Field]) -> Result<Vec<DebugMember>, JdwpError> {
        let ids: Vec<u64> = members.iter().map(|member| member.id).collect();
        let values = self.field_values(object, &ids).await?;
        let mut read = Vec::with_capacity(members.len());
        for (member, value) in members.iter().zip(values) {
            let text = match value {
                JdwpValue::Primitive => continue,
                JdwpValue::Object(0) => None,
                JdwpValue::Object(object) => match self.shape(object).await? {
                    ValueShape::Scalar { value } => self.text(object, value).await?,
                    _ => continue,
                },
            };
            read.push(DebugMember {
                name: member.name.clone(),
                value: text,
            });
        }
        Ok(read)
    }

    async fn length(&self, object: u64, field: u64) -> Result<Option<u64>, JdwpError> {
        let Some(JdwpValue::Object(array @ 1..)) = self.field_values(object, &[field]).await?.first().copied() else {
            return Ok(None);
        };
        self.ask(
            requests::ARRAY_LENGTH,
            |writer| writer.id(array, IdKind::Object),
            |mut reader| Ok(u64::try_from(reader.i32()?).ok()),
        )
        .await
    }
}

fn read_values(mut reader: Reader<'_>) -> Result<Vec<JdwpValue>, JdwpError> {
    (0..reader.count(1)?).map(|_| reader.value()).collect()
}
