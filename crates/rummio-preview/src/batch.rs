// Compile against each format's native Arrow ABI.
use super::{
    arrays::{Array, RecordBatch},
    cast,
    types::{DataType, Schema},
};
use crate::{Error, Field};

pub fn fields(schema: &Schema) -> Result<Vec<Field>, Error> {
    if schema.fields().len() > 4096 {
        return Err(Error::Budget);
    }
    Ok(schema
        .fields()
        .iter()
        .map(|f| Field {
            name: f.name().clone(),
            kind: f.data_type().to_string(),
        })
        .collect())
}

fn cell(array: &dyn Array, row: usize) -> Result<String, Error> {
    if array.is_null(row) {
        return Ok("NULL".into());
    }
    match array.data_type() {
        DataType::Binary
        | DataType::LargeBinary
        | DataType::BinaryView
        | DataType::FixedSizeBinary(_) => Ok("[binary]".into()),
        t if t.is_nested() => Ok("[nested]".into()),
        _ => cast::display::array_value_to_string(array, row)
            .map(|text| text.chars().take(256).collect())
            .map_err(|_| Error::Format),
    }
}

pub fn rows(batch: &RecordBatch, out: &mut Vec<Vec<String>>) -> Result<(), Error> {
    if batch.get_array_memory_size() > 64 * 1024 * 1024 {
        return Err(Error::Budget);
    }
    for row in 0..batch.num_rows() {
        out.push(
            batch
                .columns()
                .iter()
                .map(|c| cell(c.as_ref(), row))
                .collect::<Result<_, _>>()?,
        );
    }
    Ok(())
}
