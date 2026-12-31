"""Bellek motoru hataları."""


class MemoryError(Exception):
    """Bellek işlemi başarısız."""


class MemoryValidationError(MemoryError):
    """Kayıt veya girdi geçersiz."""


class MemoryNotFoundError(MemoryError):
    """Kayıt bulunamadı."""


class MemoryStorageError(MemoryError):
    """Depolama veya bütünlük hatası."""


class MemoryTransferError(MemoryError):
    """Dışa veya içe aktarma başarısız."""
