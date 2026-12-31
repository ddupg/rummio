use crate::{Error, Preview, ROWS, Request, selection};
use {arrow_array as arrays, arrow_cast as cast, arrow_schema as types};
mod batch {
    include!("batch.rs");
}
use futures_util::TryStreamExt;
use parquet::arrow::{ParquetRecordBatchStreamBuilder, ProjectionMask};
use rummio_storage::Store;

pub async fn validate_parquet(
    store: &Store,
    key: &str,
    props: &rummio_storage::Properties,
    footer_size: usize,
) -> Result<(), Error> {
    let reader = store.reader(key, props).await?;
    let header = reader
        .read(0..4)
        .await
        .map_err(rummio_storage::Error::from)?;
    if header.to_bytes().as_ref() != b"PAR1" {
        return Err(Error::Format);
    }
    let input = parquet_opendal::AsyncReader::new(reader, props.size)
        .with_prefetch_footer_size(footer_size);
    ParquetRecordBatchStreamBuilder::new(input)
        .await
        .map_err(|_| Error::Format)?;
    Ok(())
}

pub async fn parquet(store: &Store, key: &str, request: Request) -> Result<Preview, Error> {
    let props = store.stat(key).await?;
    let version = crate::file_version(&props, &request)?;
    let reader = store.reader(key, &props).await?;
    let input =
        parquet_opendal::AsyncReader::new(reader, props.size).with_prefetch_footer_size(16 * 1024);
    decode(input, request, version).await
}

async fn decode(
    input: parquet_opendal::AsyncReader,
    request: Request,
    version: String,
) -> Result<Preview, Error> {
    let builder = ParquetRecordBatchStreamBuilder::new(input)
        .await
        .map_err(|_| Error::Format)?;
    let total = usize::try_from(builder.metadata().file_metadata().num_rows())
        .map_err(|_| Error::Format)?;
    let offset = request.offset;
    if offset > total {
        return Err(Error::Projection);
    }
    let fields = batch::fields(builder.schema())?;
    let selected = selection(&request, fields.len())?;
    let projection = ProjectionMask::roots(builder.parquet_schema(), selected.iter().copied());
    let mut groups = vec![];
    let mut base = 0usize;
    let mut skip = 0;
    let mut decoded = 0u64;
    for (i, group) in builder.metadata().row_groups().iter().enumerate() {
        let end = base
            .checked_add(usize::try_from(group.num_rows()).map_err(|_| Error::Format)?)
            .ok_or(Error::Format)?;
        if end > offset && base < offset.saturating_add(ROWS) {
            if groups.is_empty() {
                skip = offset - base;
            }
            groups.push(i);
            for (idx, col) in group.columns().iter().enumerate() {
                if projection.leaf_included(idx) {
                    decoded = decoded.saturating_add(col.uncompressed_size() as u64);
                    if decoded > 64 * 1024 * 1024 {
                        return Err(Error::Budget);
                    }
                }
            }
        }
        base = end;
    }
    let details = vec![format!(
        "{} row groups · {} selected",
        builder.metadata().num_row_groups(),
        groups.len()
    )];
    let mut out = Vec::new();
    if offset < total {
        let mut stream = builder
            .with_projection(projection)
            .with_row_groups(groups)
            .with_offset(skip)
            .with_limit(ROWS)
            .with_batch_size(ROWS)
            .build()
            .map_err(|_| Error::Format)?;
        while let Some(batch) = stream.try_next().await.map_err(|_| Error::Format)? {
            batch::rows(&batch, &mut out)?;
        }
        if out.len() != ROWS.min(total - offset) {
            return Err(Error::Format);
        }
    }
    Ok(Preview {
        fields,
        selected,
        version,
        rows: out,
        offset,
        total,
        exact: true,
        details,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{Array, BinaryArray, Int32Array, RecordBatch};
    use parquet::arrow::ArrowWriter;
    use std::sync::Arc;
    #[tokio::test]
    async fn projection_crosses_groups_without_repeating_rows() {
        let op = opendal::Operator::new(opendal::services::Memory::default()).unwrap();
        let mut bytes = Vec::new();
        {
            let group = |start| {
                RecordBatch::try_from_iter(vec![
                    (
                        "id",
                        Arc::new(Int32Array::from_iter_values(start..start + 67)) as Arc<dyn Array>,
                    ),
                    (
                        "blob",
                        Arc::new(BinaryArray::from_iter_values(
                            (0..67).map(|_| b"secret payload".as_slice()),
                        )) as Arc<dyn Array>,
                    ),
                ])
                .unwrap()
            };
            let mut writer = ArrowWriter::try_new(&mut bytes, group(0).schema(), None).unwrap();
            for i in 0..3 {
                writer.write(&group(i * 67)).unwrap();
                writer.flush().unwrap();
            }
            writer.close().unwrap();
        }
        let len = bytes.len() as u64;
        op.write("test", bytes).await.unwrap();
        for offset in [0, 100, 200] {
            let input = parquet_opendal::AsyncReader::new(op.reader("test").await.unwrap(), len);
            let preview = decode(
                input,
                Request {
                    columns: vec![0, 1],
                    offset,
                    version: Some("test".into()),
                },
                "test".into(),
            )
            .await
            .unwrap();
            assert_eq!(preview.rows.len(), (201 - offset).min(100));
            for (i, row) in preview.rows.iter().enumerate() {
                assert_eq!(row[0], (offset + i).to_string());
                assert_eq!(row[1], "[binary]");
            }
        }
        let bad = Request {
            columns: vec![1, 1],
            ..Default::default()
        };
        assert!(matches!(selection(&bad, 2), Err(Error::Projection)));
    }
}
