package dev.bypasstunnel.app

data class ChatMessage(val fromUser: Boolean, val text: String)

/** Подключи сюда свою модель. Ошибку бросай исключением: токен тогда вернётся. */
fun interface AiBackend {
    suspend fun reply(history: List<ChatMessage>): String
}

object StubBackend : AiBackend {
    override suspend fun reply(history: List<ChatMessage>): String {
        kotlinx.coroutines.delay(700)
        return "Нейросеть пока не подключена. Это проверка интерфейса."
    }
}
