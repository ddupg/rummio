use crate::{Error, Preview, ROWS, Request, selection};
use {arrow_array as arrays, arrow_cast as cast, arrow_schema as types};
mod batch {
    include!("batch.rs");
}
use bytes::Bytes;
use futures_util::{TryStreamExt, future::BoxFuture};
use parquet::arrow::{ParquetRecordBatchStreamBuilder, ProjectionMask};
use parquet::{
    arrow::{arrow_reader::ArrowReaderOptions, async_reader::AsyncFileReader},
    errors::{ParquetError, Result as ParquetResult},
    file::metadata::{ParquetMetaData, ParquetMetaDataReader},
};
use rummio_storage::Store;
use std::{ops::Range, sync::Arc};

// Use the same Parquet decoder as Iceberg while keeping OpenDAL's pinned,
// coalesced range reads for standalone files.
struct Input {
    reader: opendal::Reader,
    size: u64,
    footer_hint: usize,
}

fn storage_error(error: opendal::Error) -> ParquetError {
    ParquetError::External(Box::new(error))
}

impl AsyncFileReader for Input {
    fn get_bytes(&mut self, range: Range<u64>) -> BoxFuture<'_, ParquetResult<Bytes>> {
        Box::pin(async move {
            let data = self.reader.read(range).await.map_err(storage_error)?;
            Ok(data.to_bytes())
        })
    }

    fn get_byte_ranges(
        &mut self,
        ranges: Vec<Range<u64>>,
    ) -> BoxFuture<'_, ParquetResult<Vec<Bytes>>> {
        Box::pin(async move {
            let data = self.reader.fetch(ranges).await.map_err(storage_error)?;
            Ok(data.into_iter().map(|buf| buf.to_bytes()).collect())
        })
    }

    fn get_metadata<'a>(
        &'a mut self,
        options: Option<&'a ArrowReaderOptions>,
    ) -> BoxFuture<'a, ParquetResult<Arc<ParquetMetaData>>> {
        Box::pin(async move {
            let mut reader =
                ParquetMetaDataReader::new().with_prefetch_hint(Some(self.footer_hint));
            if let Some(opts) = options {
                reader = reader
                    .with_metadata_options(Some(opts.metadata_options().clone()))
                    .with_column_index_policy(opts.column_index_policy())
                    .with_offset_index_policy(opts.offset_index_policy());
            }
            let size = self.size;
            reader.load_and_finish(self, size).await.map(Arc::new)
        })
    }
}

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
    let input = Input {
        reader,
        size: props.size,
        footer_hint: footer_size,
    };
    ParquetRecordBatchStreamBuilder::new(input)
        .await
        .map_err(|_| Error::Format)?;
    Ok(())
}

pub async fn parquet(store: &Store, key: &str, request: Request) -> Result<Preview, Error> {
    let props = store.stat(key).await?;
    let version = crate::file_version(&props, &request)?;
    let reader = store.reader(key, &props).await?;
    let input = Input {
        reader,
        size: props.size,
        footer_hint: 16 * 1024,
    };
    decode(input, request, version).await
}

async fn decode(input: Input, request: Request, version: String) -> Result<Preview, Error> {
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
    use parquet::{arrow::ArrowWriter, basic::Compression, file::properties::WriterProperties};

    #[tokio::test]
    async fn compressed_pages_with_a_footer_larger_than_the_prefetch() {
        let op = opendal::Operator::new(opendal::services::Memory::default()).unwrap();
        let batch = RecordBatch::try_from_iter([(
            "id",
            Arc::new(Int32Array::from_iter_values(0..128)) as Arc<dyn Array>,
        )])
        .unwrap();
        for codec in [
            Compression::SNAPPY,
            Compression::ZSTD(Default::default()),
            Compression::GZIP(Default::default()),
            Compression::LZ4_RAW,
            Compression::BROTLI(Default::default()),
        ] {
            let props = WriterProperties::builder().set_compression(codec).build();
            let mut bytes = Vec::new();
            let mut writer = ArrowWriter::try_new(&mut bytes, batch.schema(), Some(props)).unwrap();
            writer.write(&batch).unwrap();
            writer.close().unwrap();
            let size = bytes.len() as u64;
            op.write("data", bytes).await.unwrap();
            let input = Input {
                reader: op.reader("data").await.unwrap(),
                size,
                footer_hint: 8,
            };
            let preview = decode(input, Request::default(), "test".into())
                .await
                .unwrap();
            assert_eq!(preview.rows[99][0], "99", "{codec:?}");
        }
    }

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
            let input = Input {
                reader: op.reader("test").await.unwrap(),
                size: len,
                footer_hint: 16 * 1024,
            };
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
